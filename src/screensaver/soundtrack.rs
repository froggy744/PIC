//! **Soundtrack**: the songs of a screensaver, decoded, played in turn and
//! over again, and heard for `rhythm.rs`. The one place that knows sound.
//!
//! Decoding is pure Rust (`symphonia`). Playing goes through the desktop's
//! own sound library (`libpulse-simple`, PipeWire and PulseAudio both have
//! it), opened when music is asked for: PIC starts without it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::rhythm::Rhythm;

/// What the file chooser offers, and what [`Song::open`] can read.
pub(super) const FILE_TYPES: [&str; 11] = [
    "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "wav", "aif", "aiff", "mp4",
];
/// The rate a song is heard at, about.
const HEARING: u32 = 11_025;
/// Sound waiting in the desktop's buffer: short, so a pause is heard at once.
const BUFFER_SECONDS: f64 = 0.25;
/// Music is never cut off: it fades when it pauses or ends.
const FADE_SECONDS: f64 = 0.35;
const CHUNK: usize = 1024;

/// A song being decoded.
struct Song {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    seconds: Option<f64>,
}

/// Interleaved samples of one packet.
struct Sound<'a> {
    samples: &'a [f32],
    rate: u32,
    channels: usize,
}

impl Song {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
            hint.with_extension(extension);
        }
        let reader = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|_| anyhow!("PIC does not know this kind of file"))?;
        let track = reader
            .default_track(TrackType::Audio)
            .context("there is no sound in it")?;
        let seconds = track
            .time_base
            .zip(track.duration)
            .and_then(|(base, duration)| base.calc_duration(duration))
            .map(|time| time.as_secs_f64());
        let decoder = track
            .codec_params
            .as_ref()
            .and_then(|parameters| parameters.audio())
            .and_then(|parameters| {
                symphonia::default::get_codecs()
                    .make_audio_decoder(parameters, &AudioDecoderOptions::default())
                    .ok()
            })
            .context("PIC does not know this kind of sound")?;
        Ok(Self {
            track: track.id,
            seconds,
            reader,
            decoder,
        })
    }

    /// Give every packet to `each` until it says stop (`false`) or the song
    /// ends. A damaged packet is left out.
    fn decode(mut self, mut each: impl FnMut(Sound) -> Result<bool>) -> Result<()> {
        let mut samples: Vec<f32> = Vec::new();
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                // A file that is cut short ends there.
                Ok(None) | Err(Error::IoError(_) | Error::ResetRequired) => return Ok(()),
                Err(error) => bail!("{error}"),
            };
            if packet.track_id != self.track {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(Error::DecodeError(_)) => continue,
                Err(Error::IoError(_)) => return Ok(()),
                Err(error) => bail!("{error}"),
            };
            samples.resize(decoded.samples_interleaved(), 0.0);
            decoded.copy_to_slice_interleaved(&mut samples);
            let sound = Sound {
                samples: &samples,
                rate: decoded.spec().rate(),
                channels: decoded.spec().channels().count().max(1),
            };
            if !sound.samples.is_empty() && !each(sound)? {
                return Ok(());
            }
        }
    }

    /// Listen to the whole song; `None` when `stop` says so meanwhile.
    fn hear(self, stop: &AtomicBool) -> Result<Option<Rhythm>> {
        let mut heard: Vec<f32> = Vec::new();
        let (mut sum, mut count) = (0.0f32, 0);
        let mut rate = f64::from(HEARING);
        self.decode(|sound| {
            let step = (sound.rate / HEARING).max(1) as usize * sound.channels;
            rate = f64::from(sound.rate) * sound.channels as f64 / step as f64;
            for sample in sound.samples {
                sum += sample;
                count += 1;
                if count >= step {
                    heard.push(sum / count as f32);
                    (sum, count) = (0.0, 0);
                }
            }
            Ok(!stop.load(Ordering::Relaxed))
        })?;
        Ok((!stop.load(Ordering::Relaxed)).then(|| Rhythm::hear(&heard, rate)))
    }
}

/// Where the music was at one moment.
struct Clock {
    song: usize,
    /// Seconds into the song: heard at `when`, and handed over so far.
    heard: f64,
    written: f64,
    when: Instant,
}

struct Shared {
    clock: Mutex<Clock>,
    paused: AtomicBool,
    stopped: AtomicBool,
}

/// Music for one screensaver. Made paused; dropping it fades it out.
pub(super) struct Soundtrack {
    shared: Arc<Shared>,
    heard: Receiver<(usize, Rhythm)>,
    /// All songs together.
    pub(super) seconds: f64,
}

impl Soundtrack {
    /// Check every file and listen to the first song, so the show starts on
    /// its beat. Takes about a second: not for the GTK thread.
    pub(super) fn prepare(paths: Vec<PathBuf>) -> Result<Self> {
        let mut seconds = 0.0;
        for path in &paths {
            let song = Song::open(path).with_context(|| could_not_play(path))?;
            seconds += song.seconds.unwrap_or(180.0);
        }
        let first = paths.first().context("no music was chosen")?;
        let shared = Arc::new(Shared {
            clock: Mutex::new(Clock {
                song: 0,
                heard: 0.0,
                written: 0.0,
                when: Instant::now(),
            }),
            paused: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
        });
        let (tell, heard) = mpsc::channel();
        if let Some(rhythm) = Song::open(first)
            .and_then(|song| song.hear(&shared.stopped))
            .with_context(|| could_not_play(first))?
        {
            let _ = tell.send((0, rhythm));
        }
        // Opened here, so a missing sound system is known before the start.
        let library = Arc::new(Pulse::load()?);
        let speaker = Speaker::open(&library, 48_000, 2)?;
        let (songs, listening) = (paths.clone(), Arc::clone(&shared));
        std::thread::spawn(move || {
            for (index, path) in songs.iter().enumerate().skip(1) {
                match Song::open(path).and_then(|song| song.hear(&listening.stopped)) {
                    Ok(Some(rhythm)) => {
                        if tell.send((index, rhythm)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(error) => eprintln!("PIC screensaver: {}: {error}", could_not_play(path)),
                }
            }
        });
        let playing = Arc::clone(&shared);
        std::thread::spawn(move || {
            if let Err(error) = play(&paths, library, speaker, &playing) {
                eprintln!("PIC screensaver: the music stopped: {error:#}");
                playing.stopped.store(true, Ordering::Relaxed);
            }
        });
        Ok(Self {
            shared,
            heard,
            seconds,
        })
    }

    pub(super) fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    /// Fade out and end, now.
    pub(super) fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
    }

    /// A song that has been listened to since the last call.
    pub(super) fn heard(&self) -> Option<(usize, Rhythm)> {
        self.heard.try_recv().ok()
    }

    /// The song one hears now, and how far it is (seconds). `None` once the
    /// music has stopped for good.
    pub(super) fn position(&self) -> Option<(usize, f64)> {
        if self.shared.stopped.load(Ordering::Relaxed) {
            return None;
        }
        let clock = self
            .shared
            .clock
            .lock()
            .unwrap_or_else(|lock| lock.into_inner());
        let now = clock.heard + clock.when.elapsed().as_secs_f64();
        Some((clock.song, now.min(clock.written)))
    }
}

impl Drop for Soundtrack {
    fn drop(&mut self) {
        self.stop();
    }
}

fn could_not_play(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    format!("Could not play “{}”", name.to_string_lossy())
}

/// All songs in turn, over and over, until the soundtrack is dropped.
fn play(
    paths: &[PathBuf],
    library: Arc<Pulse>,
    mut speaker: Speaker,
    shared: &Shared,
) -> Result<()> {
    let mut gain = 0.0f32;
    let mut chunk: Vec<f32> = Vec::new();
    loop {
        let mut played = false;
        for (index, path) in paths.iter().enumerate() {
            let mut frames = 0u64;
            let result = Song::open(path).and_then(|song| {
                song.decode(|sound| {
                    if (speaker.rate, speaker.channels) != (sound.rate, sound.channels) {
                        // The last sounds of the song before, in its own rate.
                        speaker.finish();
                        speaker = Speaker::open(&library, sound.rate, sound.channels)?;
                    }
                    let step = (1.0 / (FADE_SECONDS * f64::from(sound.rate))) as f32;
                    for part in sound.samples.chunks(CHUNK * sound.channels) {
                        let stopped = || shared.stopped.load(Ordering::Relaxed);
                        while gain == 0.0 && !stopped() && shared.paused.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        let quiet = stopped() || shared.paused.load(Ordering::Relaxed);
                        if gain == 0.0 && quiet {
                            return Ok(false);
                        }
                        chunk.clear();
                        for frame in part.chunks(sound.channels) {
                            gain = (gain + if quiet { -step } else { step }).clamp(0.0, 1.0);
                            chunk.extend(frame.iter().map(|sample| sample * gain));
                        }
                        speaker.write(&chunk)?;
                        played = true;
                        frames += (part.len() / sound.channels) as u64;
                        let written = frames as f64 / f64::from(sound.rate);
                        *shared.clock.lock().unwrap_or_else(|lock| lock.into_inner()) = Clock {
                            song: index,
                            heard: written - speaker.waiting(),
                            written,
                            when: Instant::now(),
                        };
                    }
                    Ok(true)
                })
            });
            if shared.stopped.load(Ordering::Relaxed) {
                speaker.finish();
                return Ok(());
            }
            if let Err(error) = result {
                // One bad song does not end the show. The computer's sound can
                // restart, so try it again; if it stays away, no song plays.
                eprintln!("PIC screensaver: {}: {error:#}", could_not_play(path));
                std::thread::sleep(Duration::from_millis(500));
                if let Ok(again) = Speaker::open(&library, speaker.rate, speaker.channels) {
                    speaker = again;
                }
            }
        }
        if !played {
            bail!("none of the songs could be played");
        }
    }
}

/// `pa_sample_spec`, `pa_buffer_attr` and the calls of `libpulse-simple`.
#[repr(C)]
struct SampleSpec {
    format: i32,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}
type Stream = *mut std::ffi::c_void;
type Text = *const std::ffi::c_char;
type New = unsafe extern "C" fn(
    Text,
    Text,
    i32,
    Text,
    Text,
    *const SampleSpec,
    *const std::ffi::c_void,
    *const BufferAttr,
    *mut i32,
) -> Stream;

struct Pulse {
    new: New,
    write: unsafe extern "C" fn(Stream, *const std::ffi::c_void, usize, *mut i32) -> i32,
    latency: unsafe extern "C" fn(Stream, *mut i32) -> u64,
    drain: unsafe extern "C" fn(Stream, *mut i32) -> i32,
    free: unsafe extern "C" fn(Stream),
    /// The functions above live in it.
    _library: libloading::Library,
}

impl Pulse {
    fn load() -> Result<Self> {
        let missing = "Could not play music: the sound library libpulse is missing";
        // SAFETY: a system library with no start-up code of note; the types
        // are those of pulse/simple.h, unchanged since 2007.
        unsafe {
            let library = libloading::Library::new("libpulse-simple.so.0").context(missing)?;
            Ok(Self {
                new: *library.get(b"pa_simple_new\0").context(missing)?,
                write: *library.get(b"pa_simple_write\0").context(missing)?,
                latency: *library.get(b"pa_simple_get_latency\0").context(missing)?,
                drain: *library.get(b"pa_simple_drain\0").context(missing)?,
                free: *library.get(b"pa_simple_free\0").context(missing)?,
                _library: library,
            })
        }
    }
}

/// One open playback stream.
struct Speaker {
    library: Arc<Pulse>,
    stream: Stream,
    rate: u32,
    channels: usize,
}

// SAFETY: a `pa_simple` may be used from any thread, one at a time; a
// `Speaker` has one owner.
unsafe impl Send for Speaker {}

impl Speaker {
    fn open(library: &Arc<Pulse>, rate: u32, channels: usize) -> Result<Self> {
        const PLAYBACK: i32 = 1;
        const FLOAT_32_LE: i32 = 5;
        let spec = SampleSpec {
            format: FLOAT_32_LE,
            rate,
            channels: u8::try_from(channels).context("too many channels")?,
        };
        let bytes = f64::from(rate) * channels as f64 * 4.0 * BUFFER_SECONDS;
        let buffer = BufferAttr {
            maxlength: u32::MAX,
            tlength: bytes as u32,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::MAX,
        };
        let mut error = 0;
        // SAFETY: every pointer is valid for the call or null where
        // pulse/simple.h allows it (server, device, channel map).
        let stream = unsafe {
            (library.new)(
                std::ptr::null(),
                c"PIC".as_ptr(),
                PLAYBACK,
                std::ptr::null(),
                c"Screensaver music".as_ptr(),
                &spec,
                std::ptr::null(),
                &buffer,
                &mut error,
            )
        };
        if stream.is_null() {
            bail!("Could not play music: the computer's sound did not answer ({error})");
        }
        Ok(Self {
            library: Arc::clone(library),
            stream,
            rate,
            channels,
        })
    }

    /// Waits while the buffer is full.
    fn write(&self, samples: &[f32]) -> Result<()> {
        let mut error = 0;
        // SAFETY: the stream is open, and the length is that of `samples`.
        let result = unsafe {
            (self.library.write)(
                self.stream,
                samples.as_ptr().cast(),
                std::mem::size_of_val(samples),
                &mut error,
            )
        };
        if result < 0 {
            bail!("the computer's sound went away ({error})");
        }
        Ok(())
    }

    /// Seconds until a sample written now is heard.
    fn waiting(&self) -> f64 {
        let mut error = 0;
        // SAFETY: the stream is open.
        let microseconds = unsafe { (self.library.latency)(self.stream, &mut error) };
        if error != 0 {
            return BUFFER_SECONDS;
        }
        microseconds as f64 / 1e6
    }

    /// Let what was written be heard.
    fn finish(&self) {
        // SAFETY: the stream is open.
        unsafe { (self.library.drain)(self.stream, std::ptr::null_mut()) };
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, freed once.
        unsafe { (self.library.free)(self.stream) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit WAV file of two channels with a click every half second.
    fn clicks(path: &Path, seconds: u32) {
        let rate = 44_100u32;
        let mut data = Vec::new();
        for frame in 0..rate * seconds {
            let since = f64::from(frame % (rate / 2)) / f64::from(rate);
            let sound = (since * 2000.0).sin() * (-since * 30.0).exp() * 12_000.0;
            data.extend_from_slice(&(sound as i16).to_le_bytes());
            data.extend_from_slice(&(sound as i16).to_le_bytes());
        }
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        file.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        file.extend_from_slice(&rate.to_le_bytes());
        file.extend_from_slice(&(rate * 4).to_le_bytes());
        file.extend_from_slice(b"\x04\0\x10\0data");
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(&data);
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn a_song_is_read_with_its_length_and_its_beat() {
        let path = std::env::temp_dir().join(format!("pic-clicks-{}.wav", std::process::id()));
        clicks(&path, 20);
        let song = Song::open(&path).unwrap();
        assert!((song.seconds.unwrap() - 20.0).abs() < 0.01);
        let rhythm = song.hear(&AtomicBool::new(false)).unwrap().unwrap();
        let stopped = Song::open(&path).unwrap().hear(&AtomicBool::new(true));
        std::fs::remove_file(&path).unwrap();
        assert!(stopped.unwrap().is_none());
        let pace = super::super::rhythm::Pace::fit(false, 4, 20.0);
        let mut conductor = super::super::rhythm::Conductor::new(pace, 0.2, false);
        conductor.learn(0, rhythm);
        let change = (0..1200)
            .map(|frame| f64::from(frame) / 60.0)
            .find(|at| conductor.now(0, *at, 0).is_some_and(|now| now.change))
            .unwrap();
        // On a click, as far as frames of 1/60 s allow.
        assert!(
            (change * 2.0 - (change * 2.0).round()).abs() < 0.1,
            "{change}"
        );
    }

    #[test]
    fn a_file_that_is_no_music_is_named() {
        let path = std::env::temp_dir().join(format!("pic-notes-{}.mp3", std::process::id()));
        std::fs::write(&path, "only words in here").unwrap();
        let error = Soundtrack::prepare(vec![path.clone()]).err().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(format!("{error:#}").contains("Could not play “pic-notes-"));
    }
}
