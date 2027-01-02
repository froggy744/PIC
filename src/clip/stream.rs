//! Clip stream: a GStreamer player for one clip, without a screen. The
//! picture maker and the viewer's player give it their own video sink.

use std::sync::Mutex;

use anyhow::Result;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;

use super::reader::{Input, ReadAt};

/// What is read at once from a share, and how many of those parts stay in
/// memory. The player asks for a few bytes at a time, here and there.
const PART: u64 = 512 * 1024;
const PARTS_KEPT: usize = 16;
/// More than any real index; only a damaged file asks for more at once.
const LARGEST_ANSWER: usize = 64 * 1024 * 1024;

/// Not the clip's fault: an input error, so the clip is not taken for a
/// damaged one.
fn not_available(why: &str) -> anyhow::Error {
    std::io::Error::other(format!("video playback is not available: {why}")).into()
}

/// Ready GStreamer, once.
pub fn start() -> Result<()> {
    static STARTED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    STARTED
        .get_or_init(|| {
            gst::init().map_err(|error| error.to_string())?;
            gstgtk4::plugin_register_static().map_err(|error| error.to_string())
        })
        .clone()
        .map_err(|error| not_available(&error))
}

/// A player that is not started yet. Without `sound` the clip's sound is not
/// even decoded.
pub fn player(video_sink: &gst::Element, sound: bool) -> Result<gst::Element> {
    start()?;
    // Not playbin3: with GStreamer 1.26 (Debian 13) about 1 start in 200 never
    // ends, whatever the file type.
    let player = gst::ElementFactory::make("playbin")
        .property("video-sink", video_sink)
        .build()
        .map_err(|_| not_available("GStreamer's playback plugin is missing"))?;
    player.set_property_from_str(
        "flags",
        if sound {
            "video+audio+soft-volume+deinterlace"
        } else {
            "video+deinterlace"
        },
    );
    if let Some(pad) = video_sink.static_pad("sink") {
        pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
            if let Some(event) = info.event().and_then(with_full_colours) {
                info.data = Some(gst::PadProbeData::Event(event));
            }
            gst::PadProbeReturn::Ok
        });
    }
    player.connect("deep-element-added", false, |values| {
        report_no_picture(&values[2].get().ok()?);
        None
    });
    Ok(player)
}

/// The format of a clip that does not name its colours in full, with the
/// usual ones filled in. Without them GStreamer keeps the narrow range of
/// video for the screen: grey for black and for white.
fn with_full_colours(event: &gst::Event) -> Option<gst::Event> {
    use gstreamer_video::{
        VideoColorMatrix as Matrix, VideoColorPrimaries as Primaries, VideoColorRange as Range,
        VideoColorimetry as Colours, VideoTransferFunction as Transfer,
    };
    let gst::EventView::Caps(format) = event.view() else {
        return None;
    };
    let mut format = format.caps_owned();
    let fields = format.make_mut().structure_mut(0)?;
    let named = fields.get::<String>("colorimetry").ok()?;
    let colours = named.parse::<Colours>().ok()?;
    let high = fields
        .get::<i32>("height")
        .is_ok_and(|height| height >= 720);
    let full = Colours::new(
        match colours.range() {
            Range::Unknown => Range::Range16_235,
            range => range,
        },
        match colours.matrix() {
            Matrix::Unknown if high => Matrix::Bt709,
            Matrix::Unknown => Matrix::Bt601,
            matrix => matrix,
        },
        match colours.transfer() {
            Transfer::Unknown => Transfer::Bt709,
            transfer => transfer,
        },
        match colours.primaries() {
            Primaries::Unknown => Primaries::Bt709,
            primaries => primaries,
        },
    );
    if full == colours
        || fields
            .get::<String>("format")
            .is_ok_and(|name| name.contains("RGB"))
    {
        return None;
    }
    fields.set("colorimetry", full.to_string());
    Some(
        gst::event::Caps::builder(&format)
            .seqnum(event.seqnum())
            .build(),
    )
}

/// A clip cut off before its first picture ends without a word from
/// GStreamer, and the player would wait for ever.
fn report_no_picture(part: &gst::Element) {
    let video_parser = part.factory().is_some_and(|factory| {
        let class = factory.metadata("klass").unwrap_or_default();
        class.contains("Parser") && class.contains("Video")
    });
    let Some(pad) = part.static_pad("src").filter(|_| video_parser) else {
        return;
    };
    let some = std::sync::atomic::AtomicBool::new(false);
    let (part, wanted) = (
        part.downgrade(),
        gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM,
    );
    pad.add_probe(wanted, move |_, info| {
        use std::sync::atomic::Ordering::Relaxed;
        match &info.data {
            Some(gst::PadProbeData::Buffer(_)) => some.store(true, Relaxed),
            Some(gst::PadProbeData::Event(event))
                if event.type_() == gst::EventType::Eos && !some.load(Relaxed) =>
            {
                if let Some(part) = part.upgrade() {
                    gst::element_error!(part, gst::StreamError::Decode, ("no picture"));
                }
            }
            _ => {}
        }
        gst::PadProbeReturn::Ok
    });
}

/// Give the player its clip.
pub fn load(player: &gst::Element, input: Input) -> Result<()> {
    match input {
        Input::File(path) => player.set_property("uri", gst::glib::filename_to_uri(path, None)?),
        Input::Parts(file) => {
            let feed = std::sync::Arc::new(Mutex::new(Feed {
                file,
                at: 0,
                parts: Vec::new(),
            }));
            player.connect("source-setup", false, move |values| {
                let source = values[1].get::<gst::Element>().ok()?;
                if let Ok(source) = source.downcast::<gst_app::AppSrc>() {
                    feed_source(&source, feed.clone());
                }
                None
            });
            player.set_property("uri", "appsrc://");
        }
    }
    Ok(())
}

/// A clip on a share, as the player sees it: a file it can read anywhere.
/// Front to back would do for most clips, but one that holds all its picture
/// before all its sound then never starts.
struct Feed {
    file: Box<dyn ReadAt>,
    at: u64,
    /// The parts read last, the newest at the end.
    parts: Vec<(u64, Vec<u8>)>,
}

impl Feed {
    /// What the player asks for, in full: a film's index is several MB in one
    /// piece. After a short answer an MP4 counts as incomplete, and of an AVI
    /// the whole film is read instead.
    fn answer(&mut self, length: u32) -> Result<Vec<u8>> {
        self.next(match length {
            // Any number of bytes.
            u32::MAX => PART as usize,
            length => (length as usize).min(LARGEST_ANSWER),
        })
    }

    /// The next `length` bytes; fewer only at the end of the file.
    fn next(&mut self, length: usize) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        while bytes.len() < length {
            let wanted = length - bytes.len();
            let within = (self.at % PART) as usize;
            let part = self.part(self.at - within as u64)?;
            let from = within.min(part.len());
            let some = &part[from..(from + wanted).min(part.len())];
            if some.is_empty() {
                break;
            }
            bytes.extend_from_slice(some);
            let count = some.len() as u64;
            self.at += count;
        }
        Ok(bytes)
    }

    fn part(&mut self, start: u64) -> Result<&[u8]> {
        let part = match self.parts.iter().position(|(at, _)| *at == start) {
            Some(known) => self.parts.remove(known),
            None => (start, self.file.read_at(start, PART as usize)?),
        };
        if self.parts.len() >= PARTS_KEPT {
            self.parts.remove(0);
        }
        self.parts.push(part);
        Ok(self.parts.last().map_or(&[], |(_, bytes)| bytes))
    }
}

fn feed_source(source: &gst_app::AppSrc, feed: std::sync::Arc<Mutex<Feed>>) {
    source.set_stream_type(gst_app::AppStreamType::RandomAccess);
    source.set_format(gst::Format::Bytes);
    source.set_size(feed.lock().unwrap().file.size() as i64);
    // For the few readers that only go front to back.
    source.set_property("blocksize", PART as u32);
    let seek = feed.clone();
    source.set_callbacks(
        gst_app::AppSrcCallbacks::builder()
            .need_data(move |source, length| {
                let mut feed = feed.lock().unwrap();
                let at = feed.at;
                match feed.answer(length) {
                    Ok(bytes) if bytes.is_empty() => {
                        let _ = source.end_of_stream();
                    }
                    Ok(bytes) => {
                        let mut buffer = gst::Buffer::from_slice(bytes);
                        if let Some(buffer) = buffer.get_mut() {
                            buffer.set_offset(at);
                        }
                        let _ = source.push_buffer(buffer);
                    }
                    Err(error) => {
                        gst::element_error!(source, gst::ResourceError::Read, ("{error:#}"));
                        let _ = source.end_of_stream();
                    }
                }
            })
            .seek_data(move |_, offset| {
                seek.lock().unwrap().at = offset;
                true
            })
            .build(),
    );
}

/// An error of the player in words for the user, and whether it is about the
/// clip's contents. Anything else may be fine another time: a share that
/// went away, a decoder that is not installed.
pub fn explain(error: &gst::message::Error) -> (String, bool) {
    let cause = error.error();
    let damaged = cause.kind::<gst::StreamError>().is_some_and(|kind| {
        !matches!(
            kind,
            gst::StreamError::CodecNotFound | gst::StreamError::TypeNotFound
        )
    }) && !missing_decoder(error);
    let text = if missing_decoder(error) {
        "The decoder for this kind of video is not installed.".to_owned()
    } else if damaged {
        "This video is damaged or not complete.".to_owned()
    } else if cause.matches(gst::StreamError::TypeNotFound) {
        "This is not a video, or a kind that PIC does not know.".to_owned()
    } else {
        cause.message().to_owned()
    };
    (text, damaged)
}

fn missing_decoder(error: &gst::message::Error) -> bool {
    error.error().matches(gst::StreamError::CodecNotFound)
        || error.error().matches(gst::CoreError::MissingPlugin)
}

/// End a player away from the GTK thread: it waits for a read that may hang
/// on a share that is gone.
pub fn end(player: gst::Element) {
    std::thread::spawn(move || {
        let _ = player.set_state(gst::State::Null);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Counted(Vec<u8>, std::sync::Arc<Mutex<usize>>);

    impl ReadAt for Counted {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
            *self.1.lock().unwrap() += 1;
            self.0.read_at(offset, length)
        }
    }

    /// Picture at the front and sound at the back, a few bytes of each in
    /// turn, as the player reads some clips.
    #[test]
    fn small_reads_here_and_there_ask_the_share_for_few_parts() {
        let bytes: Vec<u8> = (0..3_000_000_u32).map(|at| (at / 7) as u8).collect();
        let reads = std::sync::Arc::new(Mutex::new(0));
        let mut feed = Feed {
            file: Box::new(Counted(bytes.clone(), reads.clone())),
            at: 0,
            parts: Vec::new(),
        };
        for step in 0..1000 {
            for start in [step * 1000, 2_000_000 + step * 900] {
                feed.at = start as u64;
                assert_eq!(feed.next(700).unwrap(), bytes[start..start + 700]);
            }
        }
        assert_eq!(*reads.lock().unwrap(), 2 + 3);
        // Across parts, and over the end.
        feed.at = 400_000;
        assert_eq!(feed.next(1_300_000).unwrap(), bytes[400_000..1_700_000]);
        feed.at = 2_999_990;
        assert_eq!(feed.next(100).unwrap().len(), 10);
        assert!(feed.next(100).unwrap().is_empty());
    }

    #[test]
    fn the_large_index_of_a_film_is_given_in_one_piece() {
        let bytes: Vec<u8> = (0..6_000_000_u32).map(|at| (at / 7) as u8).collect();
        let mut feed = Feed {
            file: Box::new(bytes.clone()),
            at: 24,
            parts: Vec::new(),
        };
        assert!(feed.answer(4_116_240).unwrap() == bytes[24..4_116_264]);
        assert_eq!(feed.answer(u32::MAX).unwrap().len(), PART as usize);
    }
}
