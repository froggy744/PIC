//! The webcams of this computer and the live picture of one of them, through
//! GStreamer. In the Flatpak the desktop is asked first and hands one over.
use crate::clip::stream;
use crate::window::portal;
use anyhow::{Context, Result};
use gio::prelude::{DBusProxyExt, UnixFDListExtManual};
use gst::prelude::*;
use gstreamer as gst;
use gtk4::{gdk, glib};
use std::{
    cell::RefCell,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::{Path, PathBuf},
    rc::Rc,
};

/// The fastest a live picture has to be.
const SMOOTH: f64 = 15.0;
const FAST_ENOUGH: f64 = 30.0;
const WEBCAM: &str = "Video/Source";

#[derive(Clone)]
pub(super) struct Webcam {
    pub(super) name: String,
    device: gst::Device,
}

impl PartialEq for Webcam {
    fn eq(&self, other: &Self) -> bool {
        same(&self.device, &other.device)
    }
}

/// PipeWire gives a webcam a new object when something about it changes, and
/// later reports the first one as removed.
fn same(one: &gst::Device, other: &gst::Device) -> bool {
    let serial = |device: &gst::Device| {
        let facts = device.properties()?;
        let serial = facts.value("object.serial").ok()?;
        serial.serialize().ok()
    };
    one == other || serial(one).is_some_and(|number| serial(other) == Some(number))
}

/// Who lists the webcams.
enum List {
    Nobody,
    Computer(gst::DeviceMonitor),
    /// PipeWire, over the connection the desktop handed over.
    Desktop(gst::DeviceProvider, OwnedFd),
}

/// Knows the webcams that are connected, also later.
pub(super) struct Finder {
    list: List,
    /// Taken away: the list may still hold them.
    gone: Rc<RefCell<Vec<gst::Device>>>,
    _messages: Option<gst::bus::BusWatchGuard>,
}

impl Finder {
    /// `changed` is called when a webcam is connected or taken away.
    pub(super) async fn start(changed: impl Fn() + 'static) -> Result<Self> {
        let handed = match std::env::var_os("FLATPAK_ID") {
            Some(_) => Some(ask_desktop().await?),
            None => None,
        };
        let list = gio::spawn_blocking(move || {
            stream::start()?;
            Ok::<_, anyhow::Error>(match handed {
                Some(Some(handed)) => {
                    let list = gst::DeviceProviderFactory::by_name("pipewiredeviceprovider")
                        .context("GStreamer's PipeWire plugin is missing")?;
                    list.set_property("fd", handed.as_raw_fd());
                    list.start()?;
                    List::Desktop(list, handed)
                }
                Some(None) => List::Nobody,
                None => {
                    let list = gst::DeviceMonitor::new();
                    list.add_filter(Some(WEBCAM), None);
                    // GStreamer hides V4L2's own webcams once its PipeWire plugin
                    // is installed, also when PipeWire does not run.
                    list.set_show_all_devices(!pipewire_answers(&pipewire_folders()));
                    // Without any way to look for devices there is no webcam.
                    let _ = list.start();
                    List::Computer(list)
                }
            })
        })
        .await
        .unwrap_or_else(|_| anyhow::bail!("GStreamer did not start"))?;
        let bus = match &list {
            List::Nobody => None,
            List::Computer(list) => Some(list.bus()),
            List::Desktop(list, _) => Some(list.bus()),
        };
        let gone: Rc<RefCell<Vec<gst::Device>>> = Rc::default();
        let hear = {
            let gone = gone.clone();
            move |_: &gst::Bus, message: &gst::Message| {
                match message.view() {
                    gst::MessageView::DeviceAdded(added) => {
                        let added = added.device();
                        gone.borrow_mut().retain(|device| !same(device, &added));
                    }
                    gst::MessageView::DeviceRemoved(removed) => {
                        gone.borrow_mut().push(removed.device());
                    }
                    _ => return glib::ControlFlow::Continue,
                }
                changed();
                glib::ControlFlow::Continue
            }
        };
        let messages = bus.map(|bus| bus.add_watch_local(hear)).transpose()?;
        Ok(Self {
            list,
            gone,
            _messages: messages,
        })
    }

    pub(super) fn webcams(&self) -> Vec<Webcam> {
        let devices: Vec<gst::Device> = match &self.list {
            List::Nobody => Vec::new(),
            List::Computer(list) => list.devices().into_iter().collect(),
            List::Desktop(list, _) => list.devices().into_iter().collect(),
        };
        let gone = self.gone.borrow();
        let mut found: Vec<(bool, Webcam)> = devices
            .into_iter()
            .filter(|device| device.has_classes(WEBCAM))
            .filter(|device| !gone.iter().any(|gone| same(gone, device)))
            .filter(|device| device.caps().is_some_and(|caps| best_size(&caps).is_some()))
            .map(|device| {
                let direct = device
                    .create_element(None)
                    .ok()
                    .and_then(|source| source.factory())
                    .is_some_and(|factory| factory.name() == "v4l2src");
                let webcam = Webcam {
                    name: device.display_name().into(),
                    device,
                };
                (direct, webcam)
            })
            .collect();
        // PipeWire offers the same webcams a second time.
        if found.iter().any(|(direct, _)| *direct) {
            found.retain(|(direct, _)| *direct);
        }
        found.into_iter().map(|(_, webcam)| webcam).collect()
    }

    /// What to read `webcam` from.
    fn source(&self, webcam: &Webcam) -> Result<gst::Element> {
        let source = webcam.device.create_element(None)?;
        if let List::Desktop(_, handed) = &self.list {
            source.set_property("fd", handed.as_raw_fd());
        }
        Ok(source)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // Looking for devices can hang.
        match std::mem::replace(&mut self.list, List::Nobody) {
            List::Nobody => {}
            List::Computer(list) => drop(std::thread::spawn(move || list.stop())),
            List::Desktop(list, handed) => drop(std::thread::spawn(move || {
                list.stop();
                drop(handed);
            })),
        }
    }
}

/// None when there is no webcam.
async fn ask_desktop() -> Result<Option<OwnedFd>> {
    let proxy = portal::proxy("org.freedesktop.portal.Camera").await?;
    let present = proxy
        .cached_property("IsCameraPresent")
        .and_then(|value| value.get::<bool>());
    if present == Some(false) {
        return Ok(None);
    }
    portal::request(&proxy, "AccessCamera", Vec::new(), &[])
        .await?
        .context(
            "PIC may not use the webcam. You can allow it in the system settings, under Privacy.",
        )?;
    let options = glib::VariantDict::new(None).end();
    let (reply, handles) = proxy
        .connection()
        .call_with_unix_fd_list_future(
            Some(portal::DESKTOP),
            portal::PATH,
            "org.freedesktop.portal.Camera",
            "OpenPipeWireRemote",
            Some(&glib::Variant::tuple_from_iter([options])),
            None,
            gio::DBusCallFlags::NONE,
            30000,
            None::<&gio::UnixFDList>,
        )
        .await?;
    let place = reply.child_value(0).get::<glib::variant::Handle>();
    let handles = handles.context("The desktop handed no webcam over")?;
    Ok(Some(handles.get(place.map_or(0, |handle| handle.0))?))
}

/// Where PipeWire's socket can be, as its own library looks for it.
fn pipewire_folders() -> Vec<PathBuf> {
    ["PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain([PathBuf::from("/run/pipewire")])
        .collect()
}

fn pipewire_answers(folders: &[PathBuf]) -> bool {
    let name = std::env::var_os("PIPEWIRE_REMOTE").filter(|name| !name.is_empty());
    let name = name.unwrap_or_else(|| "pipewire-0".into());
    folders
        .iter()
        .any(|folder| UnixStream::connect(folder.join(Path::new(&name))).is_ok())
}

/// The largest picture a webcam sends smoothly. A webcam names many sizes, and
/// its largest one is sometimes a slide show.
fn best_size(caps: &gst::CapsRef) -> Option<gst::Caps> {
    caps.iter_with_features()
        .filter(|(size, features)| {
            matches!(size.name().as_str(), "video/x-raw" | "image/jpeg")
                && (features.is_any()
                    || features.size() == 0
                    || features.contains("memory:SystemMemory"))
        })
        .filter_map(|(size, _)| {
            let side = |name| {
                let fixed = size.get::<i32>(name).ok();
                fixed.or_else(|| Some(size.get::<gst::IntRange<i32>>(name).ok()?.max()))
            };
            let (width, height) = (side("width")?, side("height")?);
            let rate = best_rate(size);
            let speed = rate.map_or(FAST_ENOUGH, per_second);
            let mut wanted = gst::Caps::builder(size.name().as_str())
                .field("width", width)
                .field("height", height);
            if let Some(rate) = rate {
                wanted = wanted.field("framerate", rate);
            }
            // Uncompressed is better than JPEG when it is as large and smooth.
            let raw = size.name() == "video/x-raw";
            let worth = (
                speed >= SMOOTH,
                i64::from(width) * i64::from(height),
                (speed * 100.0) as i64,
                raw,
            );
            Some((worth, wanted.build()))
        })
        .max_by_key(|(worth, _)| *worth)
        .map(|(_, wanted)| wanted)
}

fn per_second(rate: gst::Fraction) -> f64 {
    f64::from(rate.numer()) / f64::from(rate.denom().max(1))
}

/// The fastest rate up to [`FAST_ENOUGH`], else the slowest one above it.
fn best_rate(size: &gst::StructureRef) -> Option<gst::Fraction> {
    if let Ok(range) = size.get::<gst::FractionRange>("framerate") {
        let enough = gst::Fraction::new(FAST_ENOUGH as i32, 1);
        return Some(enough.clamp(range.min(), range.max()));
    }
    let rates = match size.get::<gst::Fraction>("framerate") {
        Ok(rate) => vec![rate],
        Err(_) => size
            .get::<gst::List>("framerate")
            .ok()?
            .iter()
            .filter_map(|rate| rate.get::<gst::Fraction>().ok())
            .collect(),
    };
    let (slow, fast): (Vec<_>, Vec<_>) = rates
        .into_iter()
        .partition(|rate| per_second(*rate) <= FAST_ENOUGH + 0.01);
    slow.into_iter().max().or_else(|| fast.into_iter().min())
}

/// The live picture of one webcam.
pub(super) struct View {
    pipeline: gst::Pipeline,
    pub(super) frames: gdk::Paintable,
    _messages: gst::bus::BusWatchGuard,
}

impl View {
    /// `failed` gets what went wrong later, in words for the user.
    pub(super) fn open(
        finder: &Finder,
        webcam: &Webcam,
        mirrored: bool,
        failed: impl Fn(String) + 'static,
    ) -> Result<Self> {
        let source = finder.source(webcam)?;
        let pipeline = gst::parse::launch(
            "capsfilter name=size ! decodebin ! tee name=split \
             split. ! queue leaky=downstream max-size-buffers=2 ! videoflip name=mirror \
               ! videoconvert ! gtk4paintablesink name=view sync=false \
             split. ! queue leaky=downstream max-size-buffers=1 \
               ! appsink name=photo max-buffers=1 drop=true sync=false",
        )?
        .downcast::<gst::Pipeline>()
        .ok()
        .context("no pipeline")?;
        let part = |name| pipeline.by_name(name).context("incomplete pipeline");
        let first = part("size")?;
        if let Some(size) = webcam.device.caps().and_then(|caps| best_size(&caps)) {
            first.set_property("caps", size);
        }
        pipeline.add(&source)?;
        source.link(&first)?;
        let frames = part("view")?.property::<gdk::Paintable>("paintable");
        let messages = pipeline
            .bus()
            .context("pipeline without messages")?
            .add_watch_local(move |_, message| {
                match message.view() {
                    gst::MessageView::Error(error) => {
                        crate::window::debug_log(&format!(
                            "WEBCAM error={} debug={:?}",
                            error.error(),
                            error.debug()
                        ));
                        failed(explain(&error.error()));
                    }
                    gst::MessageView::Eos(_) => failed("The webcam was disconnected.".into()),
                    _ => {}
                }
                glib::ControlFlow::Continue
            })?;
        let view = Self {
            pipeline,
            frames,
            _messages: messages,
        };
        view.mirror(mirrored);
        // A webcam can take a second to open.
        view.pipeline.call_async(|pipeline| {
            let _ = pipeline.set_state(gst::State::Playing);
        });
        Ok(view)
    }

    /// Only what is shown: a photo is never mirrored.
    pub(super) fn mirror(&self, mirrored: bool) {
        if let Some(mirror) = self.pipeline.by_name("mirror") {
            let direction = if mirrored { "horiz" } else { "identity" };
            mirror.set_property_from_str("video-direction", direction);
        }
    }

    /// What the webcam sees now, for [`picture`].
    pub(super) fn now(&self) -> Option<gst::Sample> {
        self.pipeline
            .by_name("photo")?
            .property::<Option<gst::Sample>>("last-sample")
    }
}

impl Drop for View {
    fn drop(&mut self) {
        stream::end(self.pipeline.clone().upcast());
    }
}

/// A full-size picture of `sample`. Takes a moment: not on the GTK thread.
pub(super) fn picture(sample: &gst::Sample) -> Result<image::RgbImage> {
    let rgb = gst::Caps::builder("video/x-raw")
        .field("format", "RGB")
        .build();
    let limit = gst::ClockTime::from_seconds(10);
    let sample = gstreamer_video::convert_sample(sample, &rgb, limit)?;
    crate::clip::picture::rgb(&sample)
}

fn explain(error: &glib::Error) -> String {
    use gst::ResourceError::{Busy, NotAuthorized, NotFound, OpenRead, OpenReadWrite, Read};
    match error.kind::<gst::ResourceError>() {
        Some(Busy) => "Another program is using the webcam.".into(),
        Some(NotAuthorized | OpenRead | OpenReadWrite) => {
            "PIC cannot open the webcam. Another program may be using it.".into()
        }
        Some(NotFound | Read) => "The webcam was disconnected.".into(),
        _ => error.message().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn pipewire_counts_only_while_it_answers() {
        let folder = std::env::temp_dir().join(glib::uuid_string_random());
        std::fs::create_dir(&folder).unwrap();
        let folders = [folder.join("missing"), folder.clone()];
        assert!(!pipewire_answers(&folders), "nothing there");
        let running = std::os::unix::net::UnixListener::bind(folder.join("pipewire-0")).unwrap();
        assert!(pipewire_answers(&folders));
        drop(running);
        assert!(!pipewire_answers(&folders), "only its old socket is left");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_webcam_is_asked_for_its_largest_smooth_picture() {
        gst::init().unwrap();
        for (offered, wanted) in [
            // 4K only as a slide show, Full HD smooth as JPEG.
            (
                "video/x-raw, format=YUY2, width=3840, height=2160, framerate=5/1; \
                 video/x-raw, format=YUY2, width=1920, height=1080, framerate=5/1; \
                 video/x-raw, format=YUY2, width=640, height=480, framerate=30/1; \
                 image/jpeg, width=1920, height=1080, framerate={60/1, 30/1, 15/1}; \
                 image/jpeg, width=1280, height=720, framerate=60/1",
                Some("image/jpeg, width=1920, height=1080, framerate=30/1"),
            ),
            // The same size both ways: uncompressed.
            (
                "image/jpeg, width=640, height=480, framerate=30/1; \
                 video/x-raw, width=640, height=480, framerate=30/1",
                Some("video/x-raw, width=640, height=480, framerate=30/1"),
            ),
            // Nothing smooth: the largest.
            (
                "video/x-raw, width=800, height=600, framerate=10/1; \
                 video/x-raw, width=1600, height=1200, framerate=5/1",
                Some("video/x-raw, width=1600, height=1200, framerate=5/1"),
            ),
            (
                "video/x-raw, width=[1, 1280], height=[1, 720], framerate=[1/1, 120/1]",
                Some("video/x-raw, width=1280, height=720, framerate=30/1"),
            ),
            (
                "video/x-raw, width=640, height=480",
                Some("video/x-raw, width=640, height=480"),
            ),
            // Sensor data and a picture that stays on the GPU are not for PIC.
            (
                "video/x-bayer, width=640, height=480, framerate=30/1; \
                 video/x-raw(memory:DMABuf), width=640, height=480, framerate=30/1",
                None,
            ),
        ] {
            let offered = gst::Caps::from_str(offered).unwrap();
            let wanted = wanted.map(|wanted| gst::Caps::from_str(wanted).unwrap());
            assert_eq!(best_size(&offered), wanted, "{offered}");
        }
    }
}
