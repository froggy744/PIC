//! Clip picture: a still of a clip, upright, as its thumbnail and as what
//! the viewer shows before it plays. Both take the same frame.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, TimeZone, Utc};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;

use super::details::Details;
use super::{reader, stream};

/// Longest wait for a clip's first picture.
const PATIENCE: gst::ClockTime = gst::ClockTime::from_seconds(20);
/// A first picture darker than this (of 255) says nothing: a later one is
/// taken.
const DARK: u64 = 20;
/// Each one may hold a few large decoded frames.
const AT_ONCE: usize = 3;

/// The clip's picture at full size.
pub fn still(reference: &str) -> Result<image::RgbImage> {
    if let Some(kept) = take_kept(reference) {
        return Ok(kept);
    }
    Opened::open(|| reader::open(reference))?.picture()
}

/// Stills that [`inspect`] came by, for the [`still`] asked for next. Opening
/// a film on a share again takes as long as the first time, and one without
/// an index is read whole for it.
static KEPT: Mutex<(usize, Vec<(String, image::RgbImage)>)> = Mutex::new((0, Vec::new()));

/// Stills are kept until this is dropped. For a few clips at a time: they are
/// at full size.
pub struct KeptStills(());

pub fn keep_stills() -> KeptStills {
    KEPT.lock().unwrap().0 += 1;
    KeptStills(())
}

impl Drop for KeptStills {
    fn drop(&mut self) {
        let mut kept = KEPT.lock().unwrap();
        kept.0 -= 1;
        if kept.0 == 0 {
            kept.1 = Vec::new();
        }
    }
}

fn take_kept(reference: &str) -> Option<image::RgbImage> {
    let stills = &mut KEPT.lock().unwrap().1;
    let at = stills.iter().position(|(path, _)| path == reference)?;
    Some(stills.swap_remove(at).1)
}

/// What a clip that has no MP4 index says of itself.
pub fn inspect(reference: &str) -> Result<Details> {
    let clip = Opened::open(|| reader::open(reference))?;
    let found = details(&clip)?;
    if KEPT.lock().unwrap().0 > 0 {
        let picture = clip.picture()?;
        let mut kept = KEPT.lock().unwrap();
        if kept.0 > 0 {
            kept.1.retain(|(path, _)| path != reference);
            kept.1.push((reference.to_owned(), picture));
        }
    }
    Ok(found)
}

fn details(clip: &Opened) -> Result<Details> {
    let (width, height) = clip.frame()?.dimensions();
    Ok(Details {
        filmed: clip.filmed,
        length_ms: clip.length().mseconds() as i64,
        width,
        height,
    })
}

/// A clip standing at a picture.
struct Opened {
    player: gst::Element,
    frames: gst_app::AppSink,
    picture: Option<gst::Sample>,
    filmed: Option<DateTime<Utc>>,
    _turn: Turn,
}

impl Opened {
    fn open(input: impl FnOnce() -> Result<reader::Input>) -> Result<Self> {
        stream::start()?;
        let turn = Turn::take();
        let input = input()?;
        let frames = gst_app::AppSink::builder()
            .caps(
                &gst::Caps::builder("video/x-raw")
                    .field("format", "RGB")
                    .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                    .build(),
            )
            .sync(false)
            .max_buffers(1)
            .build();
        let sink = gst::parse::bin_from_description(
            "videoflip name=upright video-direction=auto ! videoconvert ! videoscale name=last",
            false,
        )
        .context("video playback is not available: a GStreamer plugin is missing")?;
        sink.add(&frames)?;
        let (first, last) = (sink.by_name("upright"), sink.by_name("last"));
        let (first, last) = first.zip(last).context("incomplete picture maker")?;
        last.link(&frames)?;
        let entry = first
            .static_pad("sink")
            .context("incomplete picture maker")?;
        sink.add_pad(&gst::GhostPad::with_target(&entry)?)?;

        let player = stream::player(sink.upcast_ref(), false)?;
        stream::load(&player, input)?;
        let mut clip = Self {
            player,
            frames,
            picture: None,
            filmed: None,
            _turn: turn,
        };
        let _ = clip.player.set_state(gst::State::Paused);
        clip.wait()?;
        Ok(clip)
    }

    /// Until the picture asked for is there.
    fn wait(&mut self) -> Result<()> {
        let bus = self.player.bus().context("player without messages")?;
        let wanted = [
            gst::MessageType::AsyncDone,
            gst::MessageType::Error,
            gst::MessageType::Tag,
            gst::MessageType::Eos,
        ];
        loop {
            let message = bus
                .timed_pop_filtered(PATIENCE, &wanted)
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::TimedOut))
                .context("the video gives no picture")?;
            match message.view() {
                gst::MessageView::AsyncDone(_) => {
                    // A DVD file is ready once for its sound alone.
                    self.picture = self.frames.try_pull_preroll(gst::ClockTime::ZERO);
                    if self.picture.is_some() {
                        return Ok(());
                    }
                }
                gst::MessageView::Eos(_) => anyhow::bail!("no picture in this video file"),
                gst::MessageView::Tag(tag) => {
                    let date = tag
                        .tags()
                        .get::<gst::tags::DateTime>()
                        .map(|date| date.get());
                    self.filmed = self.filmed.or_else(|| to_utc(&date?));
                }
                gst::MessageView::Error(error) => {
                    let (text, damaged) = stream::explain(error);
                    // The thumbnail cache remembers a damaged file, and tries
                    // again after any input error.
                    if damaged {
                        anyhow::bail!(text);
                    }
                    return Err(std::io::Error::other(text).into());
                }
                _ => {}
            }
        }
    }

    fn length(&self) -> gst::ClockTime {
        self.player
            .query_duration::<gst::ClockTime>()
            .unwrap_or_default()
    }

    fn frame(&self) -> Result<image::RgbImage> {
        let sample = self
            .picture
            .as_ref()
            .context("no picture in this video file")?;
        rgb(sample)
    }

    fn picture(mut self) -> Result<image::RgbImage> {
        let first = self.frame()?;
        if brightness(&first) >= DARK {
            return Ok(first);
        }
        let later = (self.length() / 10).min(gst::ClockTime::from_seconds(5));
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT;
        if later.is_zero() || self.player.seek_simple(flags, later).is_err() {
            return Ok(first);
        }
        match self.wait().and_then(|()| self.frame()) {
            Ok(picture) => Ok(picture),
            Err(_) => Ok(first),
        }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = self.player.set_state(gst::State::Null);
    }
}

fn to_utc(date: &gst::DateTime) -> Option<DateTime<Utc>> {
    let date = date.to_utc().ok()?;
    Utc.with_ymd_and_hms(
        date.year(),
        date.month()? as u32,
        date.day()? as u32,
        date.hour()? as u32,
        date.minute()? as u32,
        date.second()? as u32,
    )
    .single()
}

/// The picture of an RGB sample.
pub fn rgb(sample: &gst::Sample) -> Result<image::RgbImage> {
    let info = sample
        .caps()
        .and_then(|caps| gstreamer_video::VideoInfo::from_caps(caps).ok())
        .context("unknown picture size")?;
    let buffer = sample.buffer().context("empty picture")?;
    let data = buffer.map_readable()?;
    let (width, height) = (info.width(), info.height());
    let (row, stride) = (width as usize * 3, info.stride()[0] as usize);
    let mut pixels = Vec::with_capacity(row * height as usize);
    for line in data.chunks(stride).take(height as usize) {
        pixels.extend_from_slice(line.get(..row).context("short picture")?);
    }
    image::RgbImage::from_raw(width, height, pixels).context("short picture")
}

fn brightness(image: &image::RgbImage) -> u64 {
    // Every 97th byte: near enough, and quick for a 4K frame.
    let (sum, count) = image
        .as_raw()
        .iter()
        .step_by(97)
        .fold((0_u64, 0_u64), |(sum, count), value| {
            (sum + u64::from(*value), count + 1)
        });
    sum.checked_div(count).unwrap_or(0)
}

/// One of a few clips open at the same time.
struct Turn;

static OPEN: Mutex<usize> = Mutex::new(0);
static LEFT: Condvar = Condvar::new();

impl Turn {
    fn take() -> Self {
        let mut open = OPEN.lock().unwrap();
        while *open >= AT_ONCE {
            open = LEFT.wait_timeout(open, Duration::from_secs(1)).unwrap().0;
        }
        *open += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *OPEN.lock().unwrap() -= 1;
        LEFT.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes one clip per file type with ffmpeg: a black, a grey, a white and
    /// a red stripe.
    #[test]
    #[ignore = "needs ffmpeg and GStreamer's decoders; run with --ignored"]
    fn every_file_type_gives_its_length_and_a_picture_in_true_colours() {
        let folder = std::env::temp_dir().join(format!("pic-clip-types-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let stripes = folder.join("stripes.png");
        let colours = [[0, 0, 0], [128, 128, 128], [255, 255, 255], [255, 0, 0]];
        image::RgbImage::from_fn(640, 360, |x, _| image::Rgb(colours[x as usize / 160]))
            .save(&stripes)
            .unwrap();
        let mut failed = Vec::new();
        for (name, codec) in [
            ("a.mp4", "libx264 -pix_fmt yuv420p"),
            ("b.mov", "libx265 -tag:v hvc1 -pix_fmt yuv420p"),
            ("c.avi", "mjpeg -q:v 2 -pix_fmt yuvj422p"),
            ("d.mpg", "mpeg1video -q:v 2"),
            ("e.3gp", "mpeg4 -q:v 2 -c:a aac"),
            (
                "f.webm",
                "libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 2M",
            ),
            ("g.mkv", "mpeg4 -q:v 2"),
            ("h.m2ts", "mpeg2video -q:v 2"),
            ("i.vob", "mpeg2video -q:v 2"),
        ] {
            let clip = folder.join(name);
            let made = std::process::Command::new("ffmpeg")
                .args("-loglevel error -loop 1 -framerate 25 -t 3 -i".split(' '))
                .arg(&stripes)
                .args("-f lavfi -t 3 -i sine=440 -c:v".split(' '))
                .args(codec.split(' '))
                .arg(&clip)
                .status()
                .unwrap();
            assert!(made.success(), "{name}");
            // In one piece, and part by part as from a share.
            for shared in [false, true] {
                let open = || match shared {
                    false => Ok(reader::Input::File(clip.clone())),
                    true => Ok(reader::Input::Parts(reader::file_in_parts(&clip)?)),
                };
                let started = std::time::Instant::now();
                let found = Opened::open(open).and_then(|clip| details(&clip));
                let picture = Opened::open(open).and_then(Opened::picture);
                let took = started.elapsed();
                eprintln!("{name} shared={shared} {} ms {found:?}", took.as_millis());
                let (Ok(found), Ok(picture)) = (found, picture) else {
                    failed.push((name, shared));
                    continue;
                };
                // GStreamer only estimates the length of such a file.
                let most = if name == "d.mpg" { 3800 } else { 3600 };
                assert!((2900..most).contains(&found.length_ms), "{name} {found:?}");
                assert_eq!((found.width, found.height), (640, 360), "{name}");
                for (stripe, colour) in colours.iter().enumerate() {
                    let seen = picture.get_pixel(stripe as u32 * 160 + 80, 180).0;
                    let off = seen.iter().zip(colour).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(off < Some(12), "{name}: {seen:?} for {colour:?}");
                }
                assert!(took < Duration::from_secs(3), "{name} took {took:?}");
            }
        }

        assert!(failed.is_empty(), "{failed:?}");

        // Cut off before its first picture ends, and not a video at all:
        // both are refused at once, not after the longest wait.
        let index_first = folder.join("cut.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args("-loglevel error -i".split(' '))
            .arg(folder.join("a.mp4"))
            .args("-c copy -movflags +faststart".split(' '))
            .arg(&index_first)
            .status()
            .unwrap();
        assert!(made.success());
        let bytes = std::fs::read(&index_first).unwrap();
        let data = bytes.windows(4).position(|four| four == b"mdat").unwrap();
        std::fs::write(&index_first, &bytes[..data + 40]).unwrap();
        let rubbish = folder.join("j.avi");
        std::fs::write(&rubbish, vec![7_u8; 50_000]).unwrap();
        for (clip, says) in [(index_first, "damaged"), (rubbish, "")] {
            let started = std::time::Instant::now();
            let error = still(clip.to_str().unwrap()).unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
            assert!(started.elapsed() < Duration::from_secs(3), "{clip:?}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A film is opened once for its details and its thumbnail, and its name
    /// may say another type than it is.
    #[test]
    #[ignore = "needs ffmpeg and GStreamer's decoders; run with --ignored"]
    fn details_and_thumbnail_open_a_film_once_whatever_its_name_says() {
        let folder = std::env::temp_dir().join(format!("pic-clip-once-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let film = folder.join("really-flash-video.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args("-loglevel error -f lavfi -i testsrc=size=320x240:rate=25:duration=2".split(' '))
            .args("-c:v flv1 -f flv".split(' '))
            .arg(&film)
            .status()
            .unwrap();
        assert!(made.success());
        let path = film.to_str().unwrap();
        let info = gio::FileInfo::new();
        info.set_size(std::fs::metadata(&film).unwrap().len() as i64);

        let stills = keep_stills();
        let found = crate::photo_metadata::read_metadata(path, &info).unwrap();
        assert_eq!((found.width, found.height), (Some(320), Some(240)));
        assert!((1900..2200).contains(&found.clip_ms.unwrap()), "{found:?}");
        // Nothing left to open: only the picture that was kept.
        std::fs::remove_file(&film).unwrap();
        assert_eq!(still(path).unwrap().dimensions(), (320, 240));
        assert!(still(path).is_err(), "a picture is given once");
        drop(stills);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
