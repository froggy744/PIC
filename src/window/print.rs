// ---------------------------------------------------------------------------
// Photo printing
//
// The bottom bar's print button shows an Adwaita photo options dialog with
// a live page preview built from the cached gallery thumbnails (paper size,
// shrink-to-fit vs crop-to-fill, 1-4 prints per page). Print then renders
// every selected photo from its file (library rotation, crops and filters
// applied) at the size it prints at, and pops the standard GTK print dialog. Choices persist
// across sessions via the settings table, together with the GTK
// printer/paper selections.
//
// This file is include!()d into the `window` module, so it shares the
// imports at the top of window.rs (gtk, adw, glib, db, Rc/RefCell, ...).
// ---------------------------------------------------------------------------

/// One point of the GTK print coordinate space equals 1/72 inch, which the
/// print backends map to the printer's real resolution. Sizes expressed in
/// these points therefore come out at their true physical size on paper.
const PT_PER_INCH: f64 = 72.0;
const PT_PER_MM: f64 = 72.0 / 25.4;

const PRINT_EXTRAS_KEY: &str = "print-extras";
const PRINT_CONFIG_KEY: &str = "print-config";
const PRINT_SETTINGS_GROUP: Option<&str> = Some("photo-settings");
const PRINT_PAGE_SETUP_GROUP: Option<&str> = Some("photo-page-setup");

/// A physical photo print size. `width_pt == 0.0` marks the "Full page"
/// pseudo-size, which fills the whole cell instead of a fixed paper size.
struct SizePreset {
    id: &'static str,
    label: &'static str,
    width_pt: f64,
    height_pt: f64,
}

const SIZE_PRESETS: &[SizePreset] = &[
    SizePreset {
        id: "full",
        label: "Printer default",
        width_pt: 0.0,
        height_pt: 0.0,
    },
    SizePreset {
        id: "wallet",
        label: "2.5 × 3.5 in",
        width_pt: 2.5 * PT_PER_INCH,
        height_pt: 3.5 * PT_PER_INCH,
    },
    SizePreset {
        id: "3.5x5",
        label: "3.5 × 5 in",
        width_pt: 3.5 * PT_PER_INCH,
        height_pt: 5.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "4x6",
        label: "4 × 6 in",
        width_pt: 4.0 * PT_PER_INCH,
        height_pt: 6.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "5x7",
        label: "5 × 7 in",
        width_pt: 5.0 * PT_PER_INCH,
        height_pt: 7.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "8x10",
        label: "8 × 10 in",
        width_pt: 8.0 * PT_PER_INCH,
        height_pt: 10.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "9x13",
        label: "9 × 13 cm",
        width_pt: 90.0 * PT_PER_MM,
        height_pt: 130.0 * PT_PER_MM,
    },
    SizePreset {
        id: "10x15",
        label: "10 × 15 cm",
        width_pt: 100.0 * PT_PER_MM,
        height_pt: 150.0 * PT_PER_MM,
    },
    SizePreset {
        id: "13x18",
        label: "13 × 18 cm",
        width_pt: 130.0 * PT_PER_MM,
        height_pt: 180.0 * PT_PER_MM,
    },
    SizePreset {
        id: "a4",
        label: "A4 (210 × 297 mm)",
        width_pt: 210.0 * PT_PER_MM,
        height_pt: 297.0 * PT_PER_MM,
    },
    SizePreset {
        id: "a3",
        label: "A3 (297 × 420 mm)",
        width_pt: 297.0 * PT_PER_MM,
        height_pt: 420.0 * PT_PER_MM,
    },
    SizePreset {
        id: "letter",
        label: "US Letter (8.5 × 11 in)",
        width_pt: 8.5 * PT_PER_INCH,
        height_pt: 11.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "legal",
        label: "US Legal (8.5 × 14 in)",
        width_pt: 8.5 * PT_PER_INCH,
        height_pt: 14.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "tabloid",
        label: "US Tabloid (11 × 17 in)",
        width_pt: 11.0 * PT_PER_INCH,
        height_pt: 17.0 * PT_PER_INCH,
    },
    SizePreset {
        id: "custom",
        label: "Custom…",
        width_pt: 0.0,
        height_pt: 0.0,
    },
];

/// The photo-specific options shown in the print dialog's custom tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum PageOrientation {
    #[default]
    Portrait,
    Landscape,
}

/// The photo-specific options shown in the print dialog's custom tab.
#[derive(Clone, Debug, PartialEq)]
struct PrintExtras {
    size_id: String,
    /// Free-form print size (size_id == "custom"), stored in points so the
    /// mm/inch unit selector is pure display and survives round trips.
    custom_width_pt: f64,
    custom_height_pt: f64,
    /// false = shrink the whole photo into the target box (letterboxed),
    /// true = fill the box and centre-crop the overflow.
    crop_to_fill: bool,
    borderless: bool,
    per_page: u32,
    orientation: PageOrientation,
}

impl Default for PrintExtras {
    fn default() -> Self {
        Self {
            size_id: "full".to_string(),
            custom_width_pt: 4.0 * PT_PER_INCH,
            custom_height_pt: 6.0 * PT_PER_INCH,
            crop_to_fill: false,
            borderless: false,
            per_page: 1,
            orientation: PageOrientation::Portrait,
        }
    }
}

/// Hard bounds for stored custom sizes, in points (10 mm to ~1.76 m).
const CUSTOM_SIZE_MIN_PT: f64 = 10.0;
const CUSTOM_SIZE_MAX_PT: f64 = 5000.0;

fn parse_extras(raw: Option<&str>) -> PrintExtras {
    let mut extras = PrintExtras::default();
    let Some(raw) = raw else {
        return extras;
    };
    for field in raw.split(';') {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
        match key {
            "size" => {
                if value == "custom" || SIZE_PRESETS.iter().any(|preset| preset.id == value) {
                    extras.size_id = value.to_string();
                }
            }
            "w" => {
                if let Ok(value) = value.parse::<f64>() {
                    if value.is_finite() {
                        extras.custom_width_pt = value.clamp(CUSTOM_SIZE_MIN_PT, CUSTOM_SIZE_MAX_PT);
                    }
                }
            }
            "h" => {
                if let Ok(value) = value.parse::<f64>() {
                    if value.is_finite() {
                        extras.custom_height_pt = value.clamp(CUSTOM_SIZE_MIN_PT, CUSTOM_SIZE_MAX_PT);
                    }
                }
            }
            "crop" => extras.crop_to_fill = value == "1",
            "borderless" => extras.borderless = value == "1",
            "per" => {
                if let Ok(count) = value.parse::<u32>() {
                    extras.per_page = count.clamp(1, 4);
                }
            }
            "orient" => {
                extras.orientation = if value == "landscape" {
                    PageOrientation::Landscape
                } else {
                    PageOrientation::Portrait
                };
            }
            _ => {}
        }
    }
    extras
}

fn extras_to_string(extras: &PrintExtras) -> String {
    format!(
        "size={};w={:.2};h={:.2};crop={};borderless={};per={};orient={}",
        extras.size_id,
        extras.custom_width_pt,
        extras.custom_height_pt,
        u8::from(extras.crop_to_fill),
        u8::from(extras.borderless),
        extras.per_page,
        match extras.orientation {
            PageOrientation::Landscape => "landscape",
            PageOrientation::Portrait => "portrait",
        }
    )
}

/// Paper dimensions with the chosen orientation applied: landscape swaps
/// the saved paper's width and height.
fn oriented_paper(paper: (f64, f64), orientation: PageOrientation) -> (f64, f64) {
    match orientation {
        PageOrientation::Portrait => paper,
        PageOrientation::Landscape => (paper.1, paper.0),
    }
}

/// Column/row split for the requested prints-per-page. 2 and 3 prints sit
/// side by side so portrait paper yields portrait cells; 4 uses a 2 × 2 grid.
fn cell_grid(per_page: u32) -> (u32, u32) {
    match per_page {
        2 => (2, 1),
        3 => (3, 1),
        4 => (2, 2),
        _ => (1, 1),
    }
}

fn find_size_preset(id: &str) -> &'static SizePreset {
    SIZE_PRESETS
        .iter()
        .find(|preset| preset.id == id)
        .unwrap_or(&SIZE_PRESETS[0])
}

/// The chosen paper size, in points. `(0, 0)` marks "Printer default" (the
/// saved page setup's paper); the custom size keeps the user's dimensions.
fn print_box_size(extras: &PrintExtras) -> (f64, f64) {
    if extras.size_id == "custom" {
        (extras.custom_width_pt, extras.custom_height_pt)
    } else {
        let preset = find_size_preset(&extras.size_id);
        (preset.width_pt, preset.height_pt)
    }
}

/// Pages needed for a selection: every photo prints once per round of
/// cells, and the final page cycles back through the selection rather
/// than leaving blanks.
fn print_page_count(photo_count: usize, per_page: u32) -> usize {
    if photo_count == 0 || per_page == 0 {
        return 0;
    }
    photo_count.div_ceil(per_page as usize)
}

/// One photo rectangle on the page, in points measured from the page origin.
struct PagePlacement {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Lay out one page: split it into cells for the prints-per-page setting and
/// return the photo rectangle for every cell. Shared by the printer drawing
/// and the dialog preview so the two can never drift apart.
fn page_placements(page_width: f64, page_height: f64, extras: &PrintExtras) -> Vec<PagePlacement> {
    let (columns, rows) = cell_grid(extras.per_page);
    let cell_width = page_width / f64::from(columns);
    let cell_height = page_height / f64::from(rows);
    // A small gutter keeps multi-up prints from touching; single prints use
    // the driver's own margins.
    let gutter = if extras.per_page > 1 {
        3.0 * PT_PER_MM
    } else {
        0.0
    };
    // The paper size is chosen separately; each photo fills its cell.
    let mut placements = Vec::with_capacity((columns * rows) as usize);
    for row in 0..rows {
        for column in 0..columns {
            let x = f64::from(column) * cell_width + gutter / 2.0;
            let y = f64::from(row) * cell_height + gutter / 2.0;
            let cell_width_here = cell_width - gutter;
            let cell_height_here = cell_height - gutter;
            if cell_width_here <= 0.0 || cell_height_here <= 0.0 {
                continue;
            }

            placements.push(PagePlacement {
                x,
                y,
                width: cell_width_here,
                height: cell_height_here,
            });
        }
    }
    placements
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub(crate) struct PhotoPrintRequest {
    pub reference: String,
    pub rotation: i32,
    pub edit_recipe: String,
    pub source_width: i64,
    pub source_height: i64,
    /// The file's catalogue fingerprint: finds its cached thumbnail.
    pub mtime: Option<i64>,
    pub size_bytes: Option<i64>,
    pub job_name: String,
}

/// Open the options at once, with each photo's cached gallery thumbnail
/// standing in on the preview. Nothing renders full size while the user
/// chooses: Print renders the files themselves at the size they print at
/// (`render_and_print`), then opens the system print dialog.
pub(crate) fn print_photos<W: IsA<gtk::Window>>(
    parent: &W,
    connection: &Rc<RefCell<Connection>>,
    activity: &Rc<activity::ActivityState>,
    requests: Vec<PhotoPrintRequest>,
) {
    if requests.is_empty() {
        return;
    }
    let weak_parent = glib::SendWeakRef::<gtk::Window>::default();
    weak_parent.set(Some(parent.upcast_ref()));
    let saved_config = db::setting(&connection.borrow(), PRINT_CONFIG_KEY).ok().flatten();
    let saved_extras = db::setting(&connection.borrow(), PRINT_EXTRAS_KEY).ok().flatten();
    let extras = Rc::new(RefCell::new(parse_extras(saved_extras.as_deref())));
    let count = requests.len();
    let job_name = if count == 1 {
        requests[0].job_name.clone()
    } else {
        format!("{count} photos")
    };
    let preview_requests: Vec<_> = requests.iter().map(print_preview_request).collect();
    // A grey placeholder holds the place of a photo whose thumbnail is not
    // cached; the print itself always renders from the file.
    let surfaces = Rc::new(RefCell::new(vec![print_placeholder_surface(); count]));
    let photo_count = Rc::new(Cell::new(count));
    let (dialog, redraw) = run_print_dialog(
        weak_parent,
        extras,
        surfaces.clone(),
        photo_count,
        std::sync::Arc::new(requests),
        job_name,
        saved_config,
        activity.clone(),
    );
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_on_close = cancelled.clone();
    dialog.connect_closed(move |_| {
        cancel_on_close.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let previews = spawn_print_renders(
        preview_requests,
        PRINT_PREVIEW_WORKERS,
        cancelled.clone(),
        crate::thumbnail_display::cached_image,
    );
    glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        let mut changed = false;
        let all_read = loop {
            match previews.try_recv() {
                Ok((index, image)) => {
                    if let Some(surface) = image.as_ref().and_then(build_page_surface) {
                        surfaces.borrow_mut()[index] = surface;
                        changed = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if changed {
            redraw();
        }
        if all_read {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// What preparing the photos led to: each photo's raster or why it has none,
/// in selection order. A photo nothing was recorded for (its worker died)
/// counts as failed, so no photo can go missing unnoticed.
struct PrintPreparation<T> {
    paths: Vec<String>,
    results: Vec<Option<Result<T, String>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PrintFailure {
    path: String,
    reason: String,
}

impl<T> PrintPreparation<T> {
    fn new(paths: Vec<String>) -> Self {
        let results = paths.iter().map(|_| None).collect();
        Self { paths, results }
    }

    fn record(&mut self, index: usize, result: Result<T, String>) {
        self.results[index] = Some(result);
    }

    /// Photos done so far, and how many of them failed.
    fn progress(&self) -> (usize, usize) {
        let done = self.results.iter().flatten();
        (done.clone().count(), done.filter(|result| result.is_err()).count())
    }

    /// The rasters to print and the photos left out.
    fn finish(self) -> (Vec<T>, Vec<PrintFailure>) {
        let mut prepared = Vec::new();
        let mut failures = Vec::new();
        for (path, result) in self.paths.into_iter().zip(self.results) {
            match result.unwrap_or_else(|| Err("Preparing it stopped unexpectedly".to_owned())) {
                Ok(raster) => prepared.push(raster),
                Err(reason) => failures.push(PrintFailure { path, reason }),
            }
        }
        (prepared, failures)
    }
}

/// Heading and body of the dialog about photos that cannot be printed.
fn print_failure_message(prepared: usize, failures: &[PrintFailure]) -> (String, String) {
    let heading = match (prepared, failures.len()) {
        (0, 1) => "Could not prepare the photo for printing".to_owned(),
        (0, failed) => format!("Could not prepare the {failed} photos for printing"),
        (_, failed) => format!(
            "{failed} of {} photos could not be prepared",
            prepared + failed
        ),
    };
    let failures: Vec<(String, String)> = failures
        .iter()
        .map(|failure| (crate::source::filename(&failure.path), failure.reason.clone()))
        .collect();
    (heading, list_failures(&failures))
}

/// Say which photos are missing from the print. With some prepared, the user
/// prints those (`print_rest`) or cancels.
fn present_print_failures(
    parent: &gtk::Window,
    prepared: usize,
    failures: &[PrintFailure],
    print_rest: impl Fn() + 'static,
) {
    let (heading, body) = print_failure_message(prepared, failures);
    let alert = adw::AlertDialog::new(Some(&heading), Some(&body));
    if prepared == 0 {
        alert.add_response("cancel", "_Close");
    } else {
        alert.add_response("cancel", "_Cancel");
        let rest = if prepared == 1 {
            "_Print 1 Photo".to_owned()
        } else {
            format!("_Print {prepared} Photos")
        };
        alert.add_response("print", &rest);
        alert.connect_response(Some("print"), move |_, _| print_rest());
    }
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.present(Some(parent));
}

/// Render every photo from its file at the size it prints at, with a
/// progress dialog, then open the system print dialog with the rasters.
/// Photos that cannot be rendered are recorded in Activity, and the user
/// decides whether to print without them.
fn render_and_print(
    weak_parent: glib::SendWeakRef<gtk::Window>,
    extras: Rc<RefCell<PrintExtras>>,
    requests: std::sync::Arc<Vec<PhotoPrintRequest>>,
    job_name: String,
    saved_config: Option<String>,
    activity: &Rc<activity::ActivityState>,
) {
    let Some(parent) = weak_parent.upgrade() else {
        return;
    };
    let count = requests.len();
    let bound = {
        let extras = extras.borrow();
        let paper = selected_page_setup(&saved_page_setup(saved_config.as_deref()), &extras)
            .paper_size();
        print_pixel_bound(
            (paper.width(gtk::Unit::Points), paper.height(gtk::Unit::Points)),
            &extras,
        )
    };
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!("[print] render {count} photo(s) at {bound} px");
    }
    let progress = gtk::ProgressBar::new();
    progress.set_show_text(true);
    progress.set_text(Some(&format!("0 of {count}")));
    let alert = adw::AlertDialog::new(Some("Preparing Photos"), None);
    alert.set_extra_child(Some(&progress));
    alert.add_response("cancel", "_Cancel");
    alert.set_close_response("cancel");
    let operation = activity.begin(
        OperationKind::Print,
        "Preparing photos to print",
        Some(count as u64),
    );
    operation.set_stop(None, None);
    let cancelled = operation.cancel_token();
    let finished = Rc::new(Cell::new(false));
    {
        let cancelled = cancelled.clone();
        let finished = finished.clone();
        alert.connect_response(None, move |_, _| {
            if !finished.get() {
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }
    alert.present(Some(&parent));
    let mut preparation = Some(PrintPreparation::new(
        requests.iter().map(|request| request.reference.clone()).collect(),
    ));
    let receiver = spawn_print_renders(
        (0..count).collect::<Vec<usize>>(),
        PRINT_RENDER_WORKERS,
        cancelled.clone(),
        move |index: &usize| {
            render_for_print(&requests[*index], bound).map_err(|error| format!("{error:#}"))
        },
    );
    let mut operation = Some(operation);
    glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            finished.set(true);
            alert.close();
            if let Some(operation) = operation.take() {
                operation.finish("Print cancelled");
            }
            persist_print_state(None, &extras.borrow());
            return glib::ControlFlow::Break;
        }
        // One raster per tick keeps the progress dialog responsive.
        match receiver.try_recv() {
            Ok((index, image)) => {
                let surface = image.and_then(|image| {
                    build_page_surface(&image)
                        .ok_or_else(|| "Could not build the page image".to_owned())
                });
                if let Some(preparation) = preparation.as_mut() {
                    preparation.record(index, surface);
                    let (done, failed) = preparation.progress();
                    progress.set_fraction(done as f64 / count as f64);
                    progress.set_text(Some(&format!("{done} of {count}")));
                    if let Some(operation) = operation.as_ref() {
                        operation.progress(done as u64, Some(count as u64), failed as u64);
                    }
                }
                glib::ControlFlow::Continue
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                finished.set(true);
                alert.close();
                let (Some(preparation), Some(operation)) = (preparation.take(), operation.take())
                else {
                    return glib::ControlFlow::Break;
                };
                let (prepared, failures) = preparation.finish();
                for failure in &failures {
                    operation.file(
                        failure.path.clone().into(),
                        crate::operation_outcome::FileOutcome::Failed,
                        failure.reason.clone(),
                    );
                }
                operation.finish(&print_summary(prepared.len(), failures.len()));
                let count = prepared.len();
                let prepared = Rc::new(prepared);
                let print = {
                    let weak_parent = weak_parent.clone();
                    let extras = extras.clone();
                    let job_name = job_name.clone();
                    let saved_config = saved_config.clone();
                    move || {
                        run_print_operation(
                            &weak_parent,
                            &extras,
                            prepared.clone(),
                            &job_name,
                            saved_config.as_deref(),
                        )
                    }
                };
                if failures.is_empty() {
                    print();
                } else {
                    persist_print_state(None, &extras.borrow());
                    if let Some(parent) = weak_parent.upgrade() {
                        present_print_failures(&parent, count, &failures, print);
                    }
                }
                glib::ControlFlow::Break
            }
        }
    });
}

/// The Activity summary of a prepared print.
fn print_summary(prepared: usize, failed: usize) -> String {
    let photos = |count: usize| format!("{count} {}", if count == 1 { "photo" } else { "photos" });
    match (prepared, failed) {
        (prepared, 0) => format!("{} ready to print", photos(prepared)),
        (0, failed) => format!("Print failed — {} could not be prepared", photos(failed)),
        (prepared, failed) => format!("{} ready to print · {failed} failed", photos(prepared)),
    }
}

/// Threads reading stand-ins from the thumbnail cache (milliseconds each).
const PRINT_PREVIEW_WORKERS: usize = 2;

/// The gallery's thumbnail request for a photo to print: the same cache
/// entry, rotation and edits the grid shows.
fn print_preview_request(request: &PhotoPrintRequest) -> crate::thumbnail_display::DisplayRequest {
    let cached_path = crate::thumbnail::cache_path(&request.reference, request.mtime, request.size_bytes)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    crate::thumbnail_display::request_for(
        cached_path,
        request.reference.clone(),
        request.mtime.unwrap_or_default(),
        request.size_bytes.unwrap_or_default(),
        request.rotation,
        request.edit_recipe.clone(),
        request.source_width,
        request.source_height,
        false,
    )
}

/// Holds the place of a photo that is not ready yet.
fn print_placeholder_surface() -> gtk::cairo::ImageSurface {
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::Rgb24, 1, 1)
        .expect("a 1x1 surface");
    if let Ok(cairo) = gtk::cairo::Context::new(&surface) {
        cairo.set_source_rgb(0.85, 0.85, 0.85);
        let _ = cairo.paint();
    }
    surface
}

/// Photos rendered at once. A RAW develop uses all cores only in parts
/// (decompression and orientation run on one); each render in flight holds
/// a full-size frame (~400 MB for 24 MP).
const PRINT_RENDER_WORKERS: usize = 3;

/// Render `requests` on up to `workers` threads, each taking the next photo
/// in selection order. Every finished photo is sent as `(index, result)`,
/// in whatever order it finishes; the channel closes when all threads end.
/// A set `cancelled` stops each thread before its next photo.
fn spawn_print_renders<T, R, F>(
    requests: Vec<T>,
    workers: usize,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    render: F,
) -> std::sync::mpsc::Receiver<(usize, R)>
where
    T: Send + Sync + 'static,
    R: Send + 'static,
    F: Fn(&T) -> R + Send + Sync + 'static,
{
    use std::sync::atomic::{AtomicUsize, Ordering};
    let requests = std::sync::Arc::new(requests);
    let render = std::sync::Arc::new(render);
    let next = std::sync::Arc::new(AtomicUsize::new(0));
    let workers = workers.clamp(1, requests.len().max(1));
    // Bounded: finished rasters wait here for the UI, at most one per worker.
    let (sender, receiver) = std::sync::mpsc::sync_channel(workers);
    for _ in 0..workers {
        let (requests, render, next, cancelled, sender) = (
            requests.clone(),
            render.clone(),
            next.clone(),
            cancelled.clone(),
            sender.clone(),
        );
        std::thread::spawn(move || loop {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(request) = requests.get(index) else {
                return;
            };
            if sender.send((index, render(request))).is_err() {
                return;
            }
        });
    }
    receiver
}

/// Upper bound on a page raster, so a very large print cannot exhaust
/// memory while the print dialog is open. 4000 px keeps a full-bleed A4
/// page above 300 DPI print quality.
const PRINT_MAX_DIMENSION: u32 = 4000;

/// Resolution each photo is rendered for on paper.
const PRINT_DPI: f64 = 300.0;
/// Long edge, in pixels, that a photo needs to print sharply: the long edge
/// of one cell (paper with the chosen orientation, split by prints per page)
/// at `PRINT_DPI`. Margins and gutters only shrink the photo, so the cell is
/// a safe upper bound. `paper` is in points, as the page setup gives it.
fn print_pixel_bound(paper: (f64, f64), extras: &PrintExtras) -> u32 {
    let (width, height) = oriented_paper(paper, extras.orientation);
    let (columns, rows) = cell_grid(extras.per_page);
    let long_edge = (width / f64::from(columns)).max(height / f64::from(rows));
    let pixels = (long_edge / PT_PER_INCH * PRINT_DPI).ceil();
    if pixels.is_finite() && pixels >= 1.0 {
        (pixels as u32).min(PRINT_MAX_DIMENSION)
    } else {
        PRINT_MAX_DIMENSION
    }
}

/// The bound goes to the render itself, so a small print develops a RAW at
/// half size and tone and detail run on the page raster, not on the full
/// photo.
fn render_for_print(
    request: &PhotoPrintRequest,
    max_dimension: u32,
) -> anyhow::Result<image::RgbaImage> {
    crate::edit::render::render_for_export(
        &request.reference,
        request.rotation,
        &request.edit_recipe,
        request.source_width,
        request.source_height,
        max_dimension,
    )
}

// ---------------------------------------------------------------------------
// Dialogs
//
// A standalone photo-options dialog runs BEFORE the print operation. Print
// dialog custom tabs (create-custom-widget) only exist in GTK's native Unix
// print dialog; Flatpak portals and the Windows/macOS native dialogs never
// show them, so the options live in our own Adwaita dialog instead.
// ---------------------------------------------------------------------------

fn run_print_dialog(
    weak_parent: glib::SendWeakRef<gtk::Window>,
    extras: Rc<RefCell<PrintExtras>>,
    surfaces: Rc<RefCell<Vec<gtk::cairo::ImageSurface>>>,
    photo_count: Rc<Cell<usize>>,
    requests: std::sync::Arc<Vec<PhotoPrintRequest>>,
    job_name: String,
    saved_config: Option<String>,
    activity: Rc<activity::ActivityState>,
) -> (adw::Dialog, Rc<dyn Fn()>) {
    let parent = weak_parent.upgrade().expect("print parent is open");
    let (dialog, redraw) = build_print_dialog(
        &extras,
        surfaces,
        photo_count,
        &job_name,
        saved_config.as_deref(),
    );
    let print_requested = Rc::new(Cell::new(false));
    if let Some(print_button) = dialog.default_widget().and_downcast::<gtk::Button>() {
        // Weak, as every handler inside a dialog: a strong one keeps the
        // closed dialog and its page images in memory.
        let dialog_for_print = dialog.downgrade();
        let requested = print_requested.clone();
        print_button.connect_clicked(move |_| {
            requested.set(true);
            if let Some(dialog) = dialog_for_print.upgrade() {
                dialog.close();
            }
        });
    }
    dialog.connect_closed(move |_| {
        if print_requested.get() {
            render_and_print(
                weak_parent.clone(),
                extras.clone(),
                requests.clone(),
                job_name.clone(),
                saved_config.clone(),
                &activity,
            );
        } else {
            persist_print_state(None, &extras.borrow());
        }
    });
    dialog.present(Some(&parent));
    (dialog, redraw)
}

/// Width below which the options move under the preview.
const PRINT_DIALOG_NARROW_SP: f64 = 680.0;

/// The photo options dialog: a header bar with Cancel and Print, the live
/// page preview filling the left side and the options in preference groups
/// on the right. The Print button is the dialog's default widget.
fn build_print_dialog(
    extras: &Rc<RefCell<PrintExtras>>,
    surfaces: Rc<RefCell<Vec<gtk::cairo::ImageSurface>>>,
    photo_count: Rc<Cell<usize>>,
    job_name: &str,
    saved_config: Option<&str>,
) -> (adw::Dialog, Rc<dyn Fn()>) {
    let dialog = adw::Dialog::new();
    dialog.set_title(if photo_count.get() == 1 {
        "Print Photo"
    } else {
        "Print Photos"
    });
    dialog.set_content_width(860);
    dialog.set_content_height(640);
    // A dialog with breakpoints must state its minimum size: narrow enough
    // for the stacked layout, tall enough for the preview and a few rows.
    dialog.set_width_request(360);
    dialog.set_height_request(520);
    dialog.add_css_class("print-options");

    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    let title = adw::WindowTitle::new(&dialog.title(), job_name);
    header.set_title_widget(Some(&title));
    let cancel_button = gtk::Button::with_mnemonic("_Cancel");
    let dialog_for_cancel = dialog.downgrade();
    cancel_button.connect_clicked(move |_| {
        if let Some(dialog) = dialog_for_cancel.upgrade() {
            dialog.close();
        }
    });
    header.pack_start(&cancel_button);
    let print_button = gtk::Button::with_mnemonic("_Print");
    print_button.add_css_class("suggested-action");
    header.pack_end(&print_button);
    dialog.set_default_widget(Some(&print_button));

    let page_setup = saved_page_setup(saved_config);


    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let (preview_pane, redraw_preview) =
        build_preview_pane(extras, surfaces, photo_count, page_setup);
    body.append(&preview_pane);
    body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    let options = build_print_options(extras, redraw_preview.clone());
    body.append(&options);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&body));
    dialog.set_child(Some(&toolbar));

    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        PRINT_DIALOG_NARROW_SP,
        adw::LengthUnit::Sp,
    ));
    narrow.add_setter(&body, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    narrow.add_setter(&options, "width-request", Some(&(-1).to_value()));
    dialog.add_breakpoint(narrow);
    (dialog, redraw_preview)
}

/// One page at a time, with explicit page navigation below the preview.
fn build_preview_pane(
    extras: &Rc<RefCell<PrintExtras>>,
    surfaces: Rc<RefCell<Vec<gtk::cairo::ImageSurface>>>,
    photo_count: Rc<Cell<usize>>,
    page_setup: gtk::PageSetup,
) -> (gtk::Widget, Rc<dyn Fn()>) {
    let pane = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pane.set_hexpand(true);
    pane.set_vexpand(true);
    pane.set_margin_top(18);
    pane.set_margin_bottom(18);
    pane.set_margin_start(18);
    pane.set_margin_end(18);

    let preview = gtk::DrawingArea::new();
    preview.set_hexpand(true);
    preview.set_vexpand(true);
    preview.set_height_request(PREVIEW_MIN_HEIGHT);
    let current_page = Rc::new(Cell::new(0usize));
    let extras_for_draw = extras.clone();
    let surfaces_for_draw = surfaces.clone();
    let page_for_draw = current_page.clone();
    let count_for_draw = photo_count.clone();
    let setup_for_draw = page_setup.clone();
    preview.set_draw_func(move |_area, cairo, width, height| {
        let extras = extras_for_draw.borrow();
        let page_setup = selected_page_setup(&setup_for_draw, &extras);
        let size = page_setup.paper_size();
        let paper = (size.width(gtk::Unit::Points), size.height(gtk::Unit::Points));
        let scale = preview_page_scale(
            f64::from(width),
            f64::from(height),
            oriented_paper(paper, extras.orientation),
        );
        draw_pages_preview(
            cairo,
            f64::from(width),
            f64::from(height),
            &surfaces_for_draw.borrow(),
            page_for_draw.get(),
            count_for_draw.get(),
            &extras,
            paper,
            scale,
            &page_setup,
        );
    });
    pane.append(&preview);

    let navigation = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    navigation.set_halign(gtk::Align::Center);
    let previous = gtk::Button::from_icon_name("go-previous-symbolic");
    previous.set_tooltip_text(Some("Previous page"));
    let page_label = gtk::Label::new(None);
    let next = gtk::Button::from_icon_name("go-next-symbolic");
    next.set_tooltip_text(Some("Next page"));
    navigation.append(&previous);
    navigation.append(&page_label);
    navigation.append(&next);
    pane.append(&navigation);

    let caption = gtk::Label::new(None);
    caption.add_css_class("dim-label");
    caption.set_wrap(false);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_max_width_chars(32);
    caption.set_justify(gtk::Justification::Center);
    pane.append(&caption);

    let redraw_preview: Rc<dyn Fn()> = {
        // Weak: the widgets' own handlers hold this closure, and the preview
        // holds the page images.
        let preview = preview.downgrade();
        let extras = extras.clone();
        let page = current_page.clone();
        let previous = previous.downgrade();
        let next = next.downgrade();
        let count = photo_count.clone();
        Rc::new(move || {
            let (Some(preview), Some(previous), Some(next)) =
                (preview.upgrade(), previous.upgrade(), next.upgrade())
            else {
                return;
            };
            let current = extras.borrow();
            let pages = print_page_count(count.get(), current.per_page).max(1);
            let shown = bounded_preview_page(page.get(), count.get(), current.per_page);
            page.set(shown);
            previous.set_sensitive(shown > 0);
            next.set_sensitive(shown + 1 < pages);
            page_label.set_text(&format!("Page {} of {pages}", shown + 1));
            let setup = selected_page_setup(&page_setup, &current);
            caption.set_text(&preview_caption(pages, &setup.paper_size().display_name(), &current));
            preview.queue_draw();
        })
    };
    let redraw_previous = redraw_preview.clone();
    let page_previous = current_page.clone();
    previous.connect_clicked(move |_| {
        page_previous.set(page_previous.get().saturating_sub(1));
        redraw_previous();
    });
    let redraw_next = redraw_preview.clone();
    next.connect_clicked(move |_| {
        current_page.set(current_page.get() + 1);
        redraw_next();
    });
    redraw_preview();
    (pane.upcast(), redraw_preview)
}

/// The options column: Page (orientation, prints per page) and Photo
/// (size, custom size, fit). Every change updates `extras` and redraws.
fn build_print_options(
    extras: &Rc<RefCell<PrintExtras>>,
    redraw_preview: Rc<dyn Fn()>,
) -> gtk::Widget {
    // Own the scroll policy instead of relying on PreferencesPage's
    // internal scroller and its implicit page padding.
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_width_request(PRINT_OPTIONS_WIDTH);
    scroller.set_vexpand(true);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 24);
    page.set_margin_top(18);
    page.set_margin_bottom(12);
    page.set_margin_start(18);
    page.set_margin_end(18);
    scroller.set_child(Some(&page));

    // Page
    let page_group = adw::PreferencesGroup::new();
    page_group.set_title("Page");
    page_group.set_margin_top(0);
    page_group.set_margin_bottom(0);

    let orientation_row = adw::ActionRow::new();
    orientation_row.set_title("Orientation");
    let orientation_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    orientation_box.add_css_class("linked");
    orientation_box.set_valign(gtk::Align::Center);
    let portrait_button = gtk::ToggleButton::with_mnemonic("P_ortrait");
    let landscape_button = gtk::ToggleButton::with_mnemonic("_Landscape");
    landscape_button.set_group(Some(&portrait_button));
    if extras.borrow().orientation == PageOrientation::Landscape {
        landscape_button.set_active(true);
    } else {
        portrait_button.set_active(true);
    }
    for (button, orientation) in [
        (&portrait_button, PageOrientation::Portrait),
        (&landscape_button, PageOrientation::Landscape),
    ] {
        let extras = extras.clone();
        let redraw = redraw_preview.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                if let Ok(mut current) = extras.try_borrow_mut() {
                    current.orientation = orientation;
                }
                redraw();
            }
        });
        orientation_box.append(button);
    }
    orientation_row.add_suffix(&orientation_box);
    page_group.add(&orientation_row);

    let borderless = adw::SwitchRow::new();
    borderless.set_title("Borderless");
    borderless.set_subtitle("Requires printer support");
    borderless.set_active(extras.borrow().borderless);
    {
        let extras = extras.clone();
        let redraw = redraw_preview.clone();
        borderless.connect_active_notify(move |row| {
            extras.borrow_mut().borderless = row.is_active();
            redraw();
        });
    }
    page_group.add(&borderless);

    page.append(&page_group);

    // Layout: how many prints share a page, arranged in two compact columns.
    let layout_group = adw::PreferencesGroup::new();
    layout_group.set_title("Layout");
    layout_group.set_margin_top(0);
    layout_group.set_margin_bottom(0);
    let layout_checks: Rc<Vec<gtk::Image>> = Rc::new(
        PRINT_LAYOUTS
            .iter()
            .map(|_| gtk::Image::from_icon_name("object-select-symbolic"))
            .collect(),
    );
    let show_layout = {
        let checks = layout_checks.clone();
        move |per_page: u32| {
            for (check, (count, _)) in checks.iter().zip(PRINT_LAYOUTS) {
                check.set_opacity(if *count == per_page { 1.0 } else { 0.0 });
            }
        }
    };
    show_layout(extras.borrow().per_page.clamp(1, 4));
    let show_layout = Rc::new(show_layout);
    let layout_grid = gtk::Grid::new();
    layout_grid.set_column_spacing(8);
    layout_grid.set_column_homogeneous(true);
    let layout_columns = [gtk::ListBox::new(), gtk::ListBox::new()];
    for (index, column) in layout_columns.iter().enumerate() {
        column.set_selection_mode(gtk::SelectionMode::None);
        column.set_hexpand(true);
        column.add_css_class("boxed-list");
        layout_grid.attach(column, index as i32, 0, 1, 1);
    }
    for (index, (check, (count, title))) in layout_checks.iter().zip(PRINT_LAYOUTS).enumerate() {
        let row = adw::ActionRow::new();
        row.set_title(title);
        row.set_hexpand(true);
        row.set_activatable(true);
        row.add_prefix(&layout_icon(*count));
        row.add_suffix(check);
        let count = *count;
        let extras = extras.clone();
        let redraw = redraw_preview.clone();
        let show_layout = show_layout.clone();
        row.connect_activated(move |_| {
            if let Ok(mut current) = extras.try_borrow_mut() {
                current.per_page = count;
            }
            show_layout(count);
            redraw();
        });
        layout_columns[index % 2].append(&row);
    }
    layout_group.add(&layout_grid);
    page.append(&layout_group);

    // Photo
    let photo_group = adw::PreferencesGroup::new();
    photo_group.set_title("Photo");
    photo_group.set_margin_top(0);
    photo_group.set_margin_bottom(0);

    let size_row = adw::ComboRow::new();
    size_row.set_title("Paper Size");
    size_row.set_model(Some(&gtk::StringList::new(
        &SIZE_PRESETS.iter().map(|preset| preset.label).collect::<Vec<_>>(),
    )));
    let active_index = SIZE_PRESETS
        .iter()
        .position(|preset| preset.id == extras.borrow().size_id)
        .unwrap_or(0);
    size_row.set_selected(active_index as u32);
    page_group.add(&size_row);

    // Custom size (mirrors the collage editor): width and height with a
    // mm/inch unit, shown only while "Custom…" is the print size. Stored
    // values are points; the rows show the chosen unit.
    let custom_width = adw::SpinRow::with_range(10.0, 2000.0, 1.0);
    custom_width.set_title("Width");
    let custom_height = adw::SpinRow::with_range(10.0, 2000.0, 1.0);
    custom_height.set_title("Height");
    let unit_row = adw::ComboRow::new();
    unit_row.set_title("Unit");
    unit_row.set_model(Some(&gtk::StringList::new(&["Millimetres", "Inches"])));
    {
        // The rows start in millimetres.
        let borrowed = extras.borrow();
        custom_width.set_value(custom_size_from_pt(borrowed.custom_width_pt, false).round());
        custom_height.set_value(custom_size_from_pt(borrowed.custom_height_pt, false).round());
        let is_custom = borrowed.size_id == "custom";
        for row in [
            custom_width.upcast_ref::<gtk::Widget>(),
            custom_height.upcast_ref(),
            unit_row.upcast_ref(),
        ] {
            row.set_visible(is_custom);
        }
    }
    page_group.add(&custom_width);
    page_group.add(&custom_height);
    page_group.add(&unit_row);

    let apply_custom_size: Rc<dyn Fn()> = {
        let extras = extras.clone();
        let unit_row = unit_row.clone();
        let custom_width = custom_width.clone();
        let custom_height = custom_height.clone();
        let redraw = redraw_preview.clone();
        Rc::new(move || {
            let inches = unit_row.selected() == 1;
            let to_pt = |value: f64| custom_size_to_pt(value, inches);
            if let Ok(mut current) = extras.try_borrow_mut() {
                current.custom_width_pt = to_pt(custom_width.value())
                    .clamp(CUSTOM_SIZE_MIN_PT, CUSTOM_SIZE_MAX_PT);
                current.custom_height_pt = to_pt(custom_height.value())
                    .clamp(CUSTOM_SIZE_MIN_PT, CUSTOM_SIZE_MAX_PT);
            }
            redraw();
        })
    };
    for spin in [&custom_width, &custom_height] {
        let apply = apply_custom_size.clone();
        spin.connect_value_notify(move |_| apply());
    }
    {
        let apply = apply_custom_size.clone();
        let rows = [custom_width.clone(), custom_height.clone()];
        unit_row.connect_selected_notify(move |row| {
            let inches = row.selected() == 1;
            for spin in &rows {
                if inches {
                    spin.set_range(0.4, 80.0);
                    spin.set_digits(1);
                    spin.adjustment().set_step_increment(0.1);
                    spin.set_value(custom_size_from_pt(custom_size_to_pt(spin.value(), false), true));
                } else {
                    let millimetres =
                        custom_size_from_pt(custom_size_to_pt(spin.value(), true), false).round();
                    spin.set_range(10.0, 2000.0);
                    spin.set_digits(0);
                    spin.adjustment().set_step_increment(1.0);
                    spin.set_value(millimetres);
                }
            }
            apply();
        });
    }
    {
        let extras = extras.clone();
        let redraw = redraw_preview.clone();
        let apply = apply_custom_size;
        let custom_rows = [
            custom_width.clone().upcast::<gtk::Widget>(),
            custom_height.clone().upcast(),
            unit_row.clone().upcast(),
        ];
        size_row.connect_selected_notify(move |row| {
            // try_borrow_mut: the dialog may emit changed signals while the
            // page draw borrows `extras`; dropping the write then is harmless
            // because draw_page reads once per print.
            let index = usize::try_from(row.selected()).unwrap_or(0);
            if let Some(preset) = SIZE_PRESETS.get(index) {
                let is_custom = preset.id == "custom";
                if is_custom {
                    // Commit the shown values before switching to custom.
                    apply();
                }
                if let Ok(mut current) = extras.try_borrow_mut() {
                    current.size_id = preset.id.to_string();
                }
                for custom_row in &custom_rows {
                    custom_row.set_visible(is_custom);
                }
            }
            redraw();
        });
    }

    // Fit: two radio rows, each saying what it does to the photo.
    let shrink_check = gtk::CheckButton::new();
    let crop_check = gtk::CheckButton::new();
    crop_check.set_group(Some(&shrink_check));
    if extras.borrow().crop_to_fill {
        crop_check.set_active(true);
    } else {
        shrink_check.set_active(true);
    }
    for (check, title, subtitle, crop_to_fill) in [
        (
            &shrink_check,
            "Shrink to fit",
            "The whole photo, with white space if the shapes differ",
            false,
        ),
        (
            &crop_check,
            "Crop to fill",
            "Fills the print size and trims the edges",
            true,
        ),
    ] {
        let row = adw::ActionRow::new();
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.add_prefix(check);
        row.set_activatable_widget(Some(check));
        let extras = extras.clone();
        let redraw = redraw_preview.clone();
        check.connect_toggled(move |check| {
            if check.is_active() {
                if let Ok(mut current) = extras.try_borrow_mut() {
                    current.crop_to_fill = crop_to_fill;
                }
                redraw();
            }
        });
        photo_group.add(&row);
    }
    page.append(&photo_group);
    scroller.upcast()
}

fn run_print_operation(
    weak_parent: &glib::SendWeakRef<gtk::Window>,
    extras: &Rc<RefCell<PrintExtras>>,
    surfaces: Rc<Vec<gtk::cairo::ImageSurface>>,
    job_name: &str,
    saved_config: Option<&str>,
) {
    let operation = gtk::PrintOperation::new();
    operation.set_job_name(job_name);
    operation.set_use_full_page(extras.borrow().borderless);
    operation.set_n_pages(print_page_count(surfaces.len(), extras.borrow().per_page) as i32);

    // Restore the printer, paper and orientation choices from the previous
    // print so the system dialog opens ready-to-go. This dialog's own
    // orientation choice always wins over the saved page setup's.
    let mut setup = gtk::PageSetup::new();
    if let Some(config) = saved_config {
        let key_file = glib::KeyFile::new();
        if key_file
            .load_from_data(config, glib::KeyFileFlags::NONE)
            .is_ok()
        {
            if let Ok(settings) =
                gtk::PrintSettings::from_key_file(&key_file, PRINT_SETTINGS_GROUP)
            {
                operation.set_print_settings(Some(&settings));
            }
            if let Ok(saved) = gtk::PageSetup::from_key_file(&key_file, PRINT_PAGE_SETUP_GROUP) {
                setup = saved;
            }
        }
    }
    setup.set_orientation(match extras.borrow().orientation {
        PageOrientation::Landscape => gtk::PageOrientation::Landscape,
        PageOrientation::Portrait => gtk::PageOrientation::Portrait,
    });
    let setup = selected_page_setup(&setup, &extras.borrow());
    operation.set_default_page_setup(Some(&setup));
    operation.set_embed_page_setup(false);
    if let Some(settings) = operation.print_settings() {
        settings.set_paper_size(&setup.paper_size());
        operation.set_print_settings(Some(&settings));
    } else {
        let settings = gtk::PrintSettings::new();
        settings.set_paper_size(&setup.paper_size());
        operation.set_print_settings(Some(&settings));
    }

    let extras_for_draw = extras.clone();
    let surfaces_for_draw = surfaces;
    operation.connect_draw_page(move |_operation, context, page_number| {
        draw_print_page(
            context,
            &surfaces_for_draw,
            page_number.max(0) as u32,
            &extras_for_draw.borrow(),
        );
    });

    let response = operation.run(
        gtk::PrintOperationAction::PrintDialog,
        weak_parent.upgrade().as_ref(),
    );

    match response {
        // Apply/InProgress mean the user accepted the print dialog: persist
        // the printer, paper and orientation choices for the next time.
        Ok(result @ (gtk::PrintOperationResult::Apply
        | gtk::PrintOperationResult::InProgress)) => {
            let key_file = glib::KeyFile::new();
            if let Some(settings) = operation.print_settings() {
                settings.to_key_file(&key_file, PRINT_SETTINGS_GROUP);
            }
            operation
                .default_page_setup()
                .to_key_file(&key_file, PRINT_PAGE_SETUP_GROUP);
            persist_print_state(Some(&key_file), &extras.borrow());
            let _ = result;
        }
        Ok(_cancelled) => {
            persist_print_state(None, &extras.borrow());
        }
        Err(error) => eprintln!("Could not print photo: {error}"),
    }
}

/// Save the print state with a short-lived connection. The shared library
/// connection is intentionally not captured by the main-loop callbacks, so a
/// fresh open keeps non-Send handles out of the worker -> main handoff.
fn persist_print_state(config_key_file: Option<&glib::KeyFile>, extras: &PrintExtras) {
    let connection = db::active_database_path().and_then(|path| db::open_existing(&path));
    let Ok(connection) = connection else {
        eprintln!("Could not open the photo library to save print options");
        return;
    };
    if let Some(key_file) = config_key_file {
        if let Err(error) = db::set_setting(&connection, PRINT_CONFIG_KEY, &key_file.to_data()) {
            eprintln!("Could not save print settings: {error}");
        }
    }
    if let Err(error) = db::set_setting(&connection, PRINT_EXTRAS_KEY, &extras_to_string(extras)) {
        eprintln!("Could not save print options: {error}");
    }
}

// ---------------------------------------------------------------------------
// Live page preview
// ---------------------------------------------------------------------------

/// The page layouts offered in the dialog: prints per page and row title.
const PRINT_LAYOUTS: &[(u32, &str)] = &[
    (1, "Single"),
    (2, "Side by Side"),
    (3, "Three in a Row"),
    (4, "2 × 2 Grid"),
];

/// A small picture of a layout: the cells of `cell_grid(per_page)` as
/// filled blocks in the row's text colour.
fn layout_icon(per_page: u32) -> gtk::DrawingArea {
    let icon = gtk::DrawingArea::new();
    icon.set_content_width(30);
    icon.set_content_height(22);
    icon.set_valign(gtk::Align::Center);
    icon.set_draw_func(move |area, cairo, width, height| {
        let (columns, rows) = cell_grid(per_page);
        let gap = 2.0;
        let cell_width = (f64::from(width) - gap * f64::from(columns - 1)) / f64::from(columns);
        let cell_height = (f64::from(height) - gap * f64::from(rows - 1)) / f64::from(rows);
        let color = area.color();
        cairo.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            0.55,
        );
        for row in 0..rows {
            for column in 0..columns {
                cairo.rectangle(
                    f64::from(column) * (cell_width + gap),
                    f64::from(row) * (cell_height + gap),
                    cell_width,
                    cell_height,
                );
            }
        }
        let _ = cairo.fill();
    });
    icon
}

/// Smallest preview height and the options column width (logical pixels).
const PREVIEW_MIN_HEIGHT: i32 = 300;
const PRINT_OPTIONS_WIDTH: i32 = 340;
/// Blank margin between the preview widget edge and the paper rectangles.
const PREVIEW_MARGIN: f64 = 12.0;

/// The page setup of the previous print (printer, paper, orientation), or
/// the system default paper (A4 or Letter, portrait).
fn saved_page_setup(saved_config: Option<&str>) -> gtk::PageSetup {
    if let Some(config) = saved_config {
        let key_file = glib::KeyFile::new();
        if key_file.load_from_data(config, glib::KeyFileFlags::NONE).is_ok() {
            if let Ok(setup) = gtk::PageSetup::from_key_file(&key_file, PRINT_PAGE_SETUP_GROUP) {
                if setup.paper_width(gtk::Unit::Points) > 0.0
                    && setup.paper_height(gtk::Unit::Points) > 0.0
                {
                    return setup;
                }
            }
        }
    }
    gtk::PageSetup::new()
}

/// Points-to-pixels scale that fits one whole page inside the visible
/// preview: the pane's height and width both bound it, so a landscape page
/// never needs scrolling on its own.
fn preview_page_scale(viewport_width: f64, viewport_height: f64, paper: (f64, f64)) -> f64 {
    let (paper_width, paper_height) = paper;
    let usable_width = viewport_width - 2.0 * PREVIEW_MARGIN;
    let usable_height = viewport_height - 2.0 * PREVIEW_MARGIN;
    if usable_width <= 0.0 || usable_height <= 0.0 || paper_width <= 0.0 || paper_height <= 0.0
    {
        return 0.0;
    }
    (usable_width / paper_width).min(usable_height / paper_height)
}

/// A custom print size as shown in the dialog (millimetres, or inches when
/// `inches`) to print points, and back.
fn custom_size_to_pt(value: f64, inches: bool) -> f64 {
    value * if inches { PT_PER_INCH } else { PT_PER_MM }
}

fn custom_size_from_pt(points: f64, inches: bool) -> f64 {
    points / if inches { PT_PER_INCH } else { PT_PER_MM }
}

fn bounded_preview_page(page: usize, photos: usize, per_page: u32) -> usize {
    page.min(print_page_count(photos, per_page).saturating_sub(1))
}

/// "2 pages · A4 · Landscape": what the printer will be sent with the paper
/// of the previous print; the paper itself is chosen in the next dialog.
fn selected_page_setup(base: &gtk::PageSetup, extras: &PrintExtras) -> gtk::PageSetup {
    let setup = base.copy();
    let (width, height) = print_box_size(extras);
    if width > 0.0 && height > 0.0 {
        let name = match extras.size_id.as_str() {
            "a4" => Some("iso_a4"),
            "a3" => Some("iso_a3"),
            "letter" => Some("na_letter"),
            "legal" => Some("na_legal"),
            "tabloid" => Some("na_tabloid"),
            _ => None,
        };
        let size = match name {
            Some(name) => gtk::PaperSize::new(Some(name)),
            None => gtk::PaperSize::new_custom(&extras.size_id, find_size_preset(&extras.size_id).label, width, height, gtk::Unit::Points),
        };
        if size.name() != base.paper_size().name() || (size.width(gtk::Unit::Points) - base.paper_size().width(gtk::Unit::Points)).abs() > 0.01 || (size.height(gtk::Unit::Points) - base.paper_size().height(gtk::Unit::Points)).abs() > 0.01 {
            setup.set_paper_size_and_default_margins(&size);
        }
    }
    setup.set_orientation(match extras.orientation {
        PageOrientation::Portrait => gtk::PageOrientation::Portrait,
        PageOrientation::Landscape => gtk::PageOrientation::Landscape,
    });
    setup
}

fn preview_caption(pages: usize, paper_name: &str, extras: &PrintExtras) -> String {
    let pages = if pages == 1 {
        "1 page".to_string()
    } else {
        format!("{pages} pages")
    };
    let orientation = match extras.orientation {
        PageOrientation::Portrait => "Portrait",
        PageOrientation::Landscape => "Landscape",
    };
    let size = if extras.size_id == "custom" {
        format!("{:.0} × {:.0} mm", extras.custom_width_pt / PT_PER_MM, extras.custom_height_pt / PT_PER_MM)
    } else if extras.size_id == "full" {
        paper_name.to_string()
    } else {
        find_size_preset(&extras.size_id).label.to_string()
    };
    format!("{pages} · {size} · {orientation}")
}

/// Draw the selected preview page with the same placements used for print.
fn draw_pages_preview(
    cairo: &gtk::cairo::Context,
    area_width: f64,
    area_height: f64,
    surfaces: &[gtk::cairo::ImageSurface],
    page: usize,
    photo_count: usize,
    extras: &PrintExtras,
    paper: (f64, f64),
    scale: f64,
    page_setup: &gtk::PageSetup,
) {
    let (paper_width, paper_height) = oriented_paper(paper, extras.orientation);
    if paper_width <= 0.0 || paper_height <= 0.0 || scale <= 0.0 {
        return;
    }
    let page_width = paper_width * scale;
    let page_height = paper_height * scale;
    let origin_x = ((area_width - page_width) / 2.0).max(PREVIEW_MARGIN);
    let origin_y = ((area_height - page_height) / 2.0).max(PREVIEW_MARGIN);
    cairo.set_source_rgb(1.0, 1.0, 1.0);
    cairo.rectangle(origin_x, origin_y, page_width, page_height);
    let _ = cairo.fill();
    cairo.set_source_rgb(0.55, 0.55, 0.55);
    cairo.set_line_width(1.0);
    cairo.rectangle(origin_x + 0.5, origin_y + 0.5, page_width - 1.0, page_height - 1.0);
    let _ = cairo.stroke();
    let (left, top, width, height) = if extras.borderless {
        (0.0, 0.0, paper_width, paper_height)
    } else {
        page_setup.set_orientation(match extras.orientation {
            PageOrientation::Portrait => gtk::PageOrientation::Portrait,
            PageOrientation::Landscape => gtk::PageOrientation::Landscape,
        });
        let unit = gtk::Unit::Points;
        let (left, top) = match extras.orientation {
            PageOrientation::Portrait => (page_setup.left_margin(unit), page_setup.top_margin(unit)),
            PageOrientation::Landscape => (page_setup.bottom_margin(unit), page_setup.left_margin(unit)),
        };
        (left, top, page_setup.page_width(unit), page_setup.page_height(unit))
    };
    let placements = page_placements(width, height, extras);
    for (cell, placement) in placements.iter().enumerate() {
        let index = page * placements.len() + cell;
        let index = if surfaces.len() == photo_count && !surfaces.is_empty() {
            index % surfaces.len()
        } else {
            index
        };
        let Some(surface) = surfaces.get(index) else {
            continue;
        };
        let image_width = f64::from(surface.width());
        let image_height = f64::from(surface.height());
        if image_width < 1.0 || image_height < 1.0 {
            continue;
        }
        draw_image_into(
            cairo,
            surface,
            image_width,
            image_height,
            origin_x + (left + placement.x) * scale,
            origin_y + (top + placement.y) * scale,
            placement.width * scale,
            placement.height * scale,
            extras.crop_to_fill,
        );
    }
}

// ---------------------------------------------------------------------------
// Page layout
// ---------------------------------------------------------------------------

/// Draw one print page: split the printable area into cells, then place a
/// selected photo in every cell at the requested size and fit mode. Cells
/// fill round-robin through the selection, so a single photo still prints
/// per_page copies and a partial last page stays full.
fn draw_print_page(
    context: &gtk::PrintContext,
    surfaces: &[gtk::cairo::ImageSurface],
    page_number: u32,
    extras: &PrintExtras,
) {
    let page_width = context.width();
    let page_height = context.height();
    if !(page_width > 0.0 && page_height > 0.0) || surfaces.is_empty() {
        return;
    }

    let cairo = context.cairo_context();
    let placements = page_placements(page_width, page_height, extras);
    for (cell, placement) in placements.iter().enumerate() {
        let surface = match surfaces
            .get((page_number as usize * placements.len() + cell) % surfaces.len())
        {
            Some(surface) => surface,
            None => continue,
        };
        let image_width = f64::from(surface.width());
        let image_height = f64::from(surface.height());
        if image_width < 1.0 || image_height < 1.0 {
            continue;
        }
        draw_image_into(
            &cairo,
            surface,
            image_width,
            image_height,
            placement.x,
            placement.y,
            placement.width,
            placement.height,
            extras.crop_to_fill,
        );
    }
}

/// Convert the rendered RGBA photo into a Cairo surface (premultiplied BGRA).
fn build_page_surface(image: &image::RgbaImage) -> Option<gtk::cairo::ImageSurface> {
    let mut data = image.as_raw().to_vec();
    for pixel in data.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        let (red, green, blue) =
            (u32::from(pixel[0]), u32::from(pixel[1]), u32::from(pixel[2]));
        pixel[0] = ((blue * alpha + 127) / 255) as u8;
        pixel[1] = ((green * alpha + 127) / 255) as u8;
        pixel[2] = ((red * alpha + 127) / 255) as u8;
    }

    let stride = gtk::cairo::Format::stride_for_width(gtk::cairo::Format::ARgb32, image.width())
        .ok()?;
    gtk::cairo::ImageSurface::create_for_data(
        data,
        gtk::cairo::Format::ARgb32,
        image.width() as i32,
        image.height() as i32,
        stride,
    )
    .ok()
}

/// Paint the photo into a rectangle, either whole (shrink to fit) or cropped
/// to fill the rectangle, always centred and aspect-true.
#[allow(clippy::too_many_arguments)]
fn draw_image_into(
    cairo: &gtk::cairo::Context,
    surface: &gtk::cairo::ImageSurface,
    image_width: f64,
    image_height: f64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    crop_to_fill: bool,
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let horizontal = width / image_width;
    let vertical = height / image_height;
    let scale = if crop_to_fill {
        horizontal.max(vertical)
    } else {
        horizontal.min(vertical)
    };
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }

    if cairo.save().is_err() {
        return;
    }
    cairo.rectangle(x, y, width, height);
    cairo.clip();
    cairo.scale(scale, scale);
    // Centre the (possibly overflowing) photo inside the target rectangle.
    let offset_x = (x + (width - image_width * scale) / 2.0) / scale;
    let offset_y = (y + (height - image_height * scale) / 2.0) / scale;
    if cairo.set_source_surface(surface, offset_x, offset_y).is_ok() {
        let _ = cairo.paint();
    }
    let _ = cairo.restore();
}

#[cfg(test)]
mod print_extras_tests {
    use super::*;

    #[test]
    fn a_raw_preview_is_its_cached_gallery_thumbnail_and_never_a_develop() {
        let directory = std::env::temp_dir().join(format!("pic-print-preview-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let thumbnail = directory.join("thumb.png");
        image::RgbaImage::from_pixel(60, 40, image::Rgba([200, 100, 50, 255]))
            .save(&thumbnail)
            .unwrap();
        let request = PhotoPrintRequest {
            reference: directory.join("never-read.NEF").to_string_lossy().into_owned(),
            rotation: 90,
            edit_recipe: String::new(),
            source_width: 6000,
            source_height: 4000,
            mtime: Some(1),
            size_bytes: Some(2),
            job_name: String::new(),
        };
        let mut preview_request = print_preview_request(&request);
        preview_request.cached_path = thumbnail.to_string_lossy().into_owned();
        let preview = crate::thumbnail_display::cached_image(&preview_request).unwrap();
        assert_eq!(preview.dimensions(), (40, 60), "library rotation applied");

        std::fs::remove_file(&thumbnail).unwrap();
        assert!(crate::thumbnail_display::cached_image(&preview_request).is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn print_renders_run_side_by_side_and_deliver_every_photo_once() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;
        let running = Arc::new(AtomicUsize::new(0));
        let most_at_once = Arc::new(AtomicUsize::new(0));
        let (running_in, most_in) = (running.clone(), most_at_once.clone());
        // Uneven render times, so photos finish out of order.
        let photos: Vec<u64> = vec![40, 5, 30, 5, 20, 5, 10];
        let receiver = spawn_print_renders(
            photos.clone(),
            3,
            Arc::new(AtomicBool::new(false)),
            move |millis: &u64| {
                let now = running_in.fetch_add(1, Ordering::SeqCst) + 1;
                most_in.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(*millis));
                running_in.fetch_sub(1, Ordering::SeqCst);
                *millis
            },
        );
        let mut delivered: Vec<(usize, u64)> = receiver.iter().collect();
        delivered.sort();
        let expected: Vec<(usize, u64)> = photos.into_iter().enumerate().collect();
        assert_eq!(delivered, expected);
        assert_eq!(most_at_once.load(Ordering::SeqCst), 3);
    }

    fn failure(path: &str, reason: &str) -> PrintFailure {
        PrintFailure {
            path: path.into(),
            reason: reason.into(),
        }
    }

    #[test]
    fn every_photo_is_printed_or_named_as_failed() {
        let paths = ["/p/a.jpg", "/p/b.NEF", "/p/c.jpg", "/p/d.jpg"];
        let mut preparation = PrintPreparation::new(paths.map(str::to_owned).to_vec());
        // Workers finish in any order; nothing arrives for d.
        preparation.record(2, Ok("c"));
        preparation.record(1, Err("No such file".to_owned()));
        preparation.record(0, Ok("a"));
        assert_eq!(preparation.progress(), (3, 1));
        let (prepared, failures) = preparation.finish();
        assert_eq!(prepared, ["a", "c"]);
        assert_eq!(
            failures,
            [
                failure("/p/b.NEF", "No such file"),
                failure("/p/d.jpg", "Preparing it stopped unexpectedly"),
            ]
        );
    }

    #[test]
    fn the_failure_message_names_the_photos() {
        let one = [failure("/p/a.jpg", "No such file")];
        assert_eq!(
            print_failure_message(0, &one),
            (
                "Could not prepare the photo for printing".into(),
                "a.jpg: No such file".into()
            )
        );
        assert_eq!(print_failure_message(9, &one).0, "1 of 10 photos could not be prepared");
        let (_, body) = print_failure_message(1, &vec![one[0].clone(); 7]);
        assert_eq!(body.lines().count(), 6);
        assert!(body.ends_with("and 2 more"));
    }

    /// Print with one good and one missing photo, then with none good: the
    /// window says so, offers the rest only when there is one, and Activity
    /// keeps the failure.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_photo_that_cannot_be_printed_is_reported() {
        adw::init().unwrap();
        let folder = std::env::temp_dir().join(format!("pic-print-failed-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let good = folder.join("good.png");
        image::RgbaImage::new(40, 30).save(&good).unwrap();
        let request = |path: &std::path::Path| PhotoPrintRequest {
            reference: path.to_string_lossy().into_owned(),
            rotation: 0,
            edit_recipe: String::new(),
            source_width: 40,
            source_height: 30,
            mtime: None,
            size_bytes: None,
            job_name: String::new(),
        };
        let missing = folder.join("missing.png");
        let window = adw::Window::new();
        window.present();
        for (requests, heading, offers_rest) in [
            (
                vec![request(&missing), request(&good)],
                "1 of 2 photos could not be prepared",
                true,
            ),
            (
                vec![request(&missing)],
                "Could not prepare the photo for printing",
                false,
            ),
        ] {
            let activity = activity::ActivityState::in_memory();
            let weak_parent = glib::SendWeakRef::<gtk::Window>::default();
            weak_parent.set(Some(window.upcast_ref()));
            render_and_print(
                weak_parent,
                Rc::new(RefCell::new(PrintExtras::default())),
                std::sync::Arc::new(requests),
                "test".into(),
                None,
                &activity,
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let alert = loop {
                glib::MainContext::default().iteration(false);
                let alert = window
                    .visible_dialog()
                    .and_downcast::<adw::AlertDialog>()
                    .filter(|alert| alert.heading().as_deref() == Some(heading));
                if let Some(alert) = alert {
                    break alert;
                }
                assert!(std::time::Instant::now() < deadline, "no dialog: {heading}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            assert!(alert.body().starts_with("missing.png: "), "{}", alert.body());
            assert_eq!(alert.has_response("print"), offers_rest);
            let library = activity.library();
            assert_eq!(activity.manager().failures(&library).len(), 1);
            alert.force_close();
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn extras_parse_uses_defaults_for_garbage() {
        let extras = parse_extras(None);
        assert_eq!(extras.size_id, "full");
        assert!(!extras.crop_to_fill);
        assert_eq!(extras.per_page, 1);

        let extras = parse_extras(Some("nonsense"));
        assert_eq!(extras.size_id, "full");

        let extras = parse_extras(Some("size=bogus;crop=yes;per=99"));
        assert_eq!(extras.size_id, "full"); // unknown size rejected
        assert!(!extras.crop_to_fill); // only 1 counts as true
        assert_eq!(extras.per_page, 4); // clamped
    }

    #[test]
    fn custom_size_round_trips_and_drives_layout() {
        let extras = parse_extras(Some("size=custom;w=288;h=432;crop=1;per=99"));
        assert_eq!(extras.size_id, "custom");
        assert!((extras.custom_width_pt - 288.0).abs() < 0.01);
        assert!((extras.custom_height_pt - 432.0).abs() < 0.01);
        assert!(extras.crop_to_fill);
        assert_eq!(extras.per_page, 4);

        let parsed = parse_extras(Some(&extras_to_string(&extras)));
        assert_eq!(parsed, extras);

        // Nonsense custom dimensions fall back to sane bounds.
        let garbage = parse_extras(Some("size=custom;w=zebra;h=-500"));
        assert!((garbage.custom_width_pt - 4.0 * PT_PER_INCH).abs() < 0.01); // default
        assert!((garbage.custom_height_pt - CUSTOM_SIZE_MIN_PT).abs() < 0.01); // clamped

        // The custom box reaches the page layout: a 100 x 200 pt custom
        // size appears centred on the page at exactly its own dimensions.
        let mut custom = PrintExtras::default();
        custom.size_id = "custom".to_string();
        custom.custom_width_pt = 100.0;
        custom.custom_height_pt = 200.0;
        let placements = page_placements(A4.0, A4.1, &custom);
        assert_eq!(placements.len(), 1);
        assert_eq!(print_box_size(&custom), (100.0, 200.0));
        assert!((placements[0].width - A4.0).abs() < 0.01);
        assert!((placements[0].height - A4.1).abs() < 0.01);
    }

    #[test]
    fn extras_round_trip() {
        let extras = PrintExtras {
            size_id: "4x6".to_string(),
            custom_width_pt: 4.0 * PT_PER_INCH,
            custom_height_pt: 6.0 * PT_PER_INCH,
            crop_to_fill: true,
            borderless: true,
            per_page: 2,
            orientation: PageOrientation::Landscape,
        };
        let parsed = parse_extras(Some(&extras_to_string(&extras)));
        assert_eq!(parsed, extras);
    }

    #[test]
    fn preview_caption_uses_selected_paper_size() {
        let extras = parse_extras(Some("size=a4;borderless=1"));
        let caption = preview_caption(2, "US Letter", &extras);
        assert!(!caption.contains("US Letter"));
        assert!(caption.contains("A4"));
        let mut bordered = extras.clone();
        bordered.borderless = false;
        assert_eq!(caption, preview_caption(2, "US Letter", &bordered));
        assert!(!PrintExtras::default().borderless);
    }

    #[test]
    fn orientation_parses_and_applies_to_paper() {
        // Missing / garbage orient falls back to portrait.
        let portrait = parse_extras(Some("size=full;orient=nonsense"));
        assert_eq!(portrait.orientation, PageOrientation::Portrait);
        let landscape = parse_extras(Some("size=full;orient=landscape"));
        assert_eq!(landscape.orientation, PageOrientation::Landscape);

        // Landscape swaps the paper; portrait keeps it as saved.
        let a4 = (595.28, 841.89);
        assert_eq!(oriented_paper(a4, PageOrientation::Portrait), a4);
        assert_eq!(oriented_paper(a4, PageOrientation::Landscape), (a4.1, a4.0));

        // The preview layout math works with the swapped paper: one full
        // page print now covers the whole landscape sheet.
        let placements = page_placements(a4.1, a4.0, &landscape);
        assert_eq!(placements.len(), 1);
        assert!((placements[0].width - a4.1).abs() < 0.01);
        assert!((placements[0].height - a4.0).abs() < 0.01);
    }

    #[test]
    fn print_bound_is_the_cell_long_edge_at_print_resolution() {
        let a4 = (210.0 * PT_PER_MM, 297.0 * PT_PER_MM);
        let mut extras = PrintExtras::default();
        assert_eq!(print_pixel_bound(a4, &extras), 3508, "A4, one per page");
        extras.per_page = 4;
        assert_eq!(print_pixel_bound(a4, &extras), 1754, "A4, four per page");
        extras.per_page = 2;
        extras.orientation = PageOrientation::Landscape;
        assert_eq!(print_pixel_bound(a4, &extras), 2481, "A4 landscape, two side by side");
        let mut small = PrintExtras::default();
        assert_eq!(
            print_pixel_bound((4.0 * PT_PER_INCH, 6.0 * PT_PER_INCH), &small),
            1800,
            "4 x 6 in paper"
        );
        small.per_page = 1;
        assert_eq!(
            print_pixel_bound((297.0 * PT_PER_MM, 420.0 * PT_PER_MM), &small),
            PRINT_MAX_DIMENSION,
            "A3 is capped"
        );
    }

    #[test]
    fn per_page_grids_place_prints_side_by_side() {
        assert_eq!(cell_grid(1), (1, 1));
        assert_eq!(cell_grid(2), (2, 1));
        assert_eq!(cell_grid(3), (3, 1));
        assert_eq!(cell_grid(4), (2, 2));
    }

    #[test]
    fn physical_sizes_map_to_print_points() {
        let four_by_six = find_size_preset("4x6");
        assert!((four_by_six.width_pt - 4.0 * PT_PER_INCH).abs() < 0.01);
        assert!((four_by_six.height_pt - 6.0 * PT_PER_INCH).abs() < 0.01);
        let ten_by_fifteen = find_size_preset("10x15");
        assert!((ten_by_fifteen.width_pt - 100.0 * PT_PER_MM).abs() < 0.01);
        // Full page has no fixed dimensions.
        assert_eq!(find_size_preset("full").width_pt, 0.0);
    }

    #[test]
    fn a4_a3_and_us_paper_sizes_map_to_print_points() {
        let a4 = find_size_preset("a4");
        assert!((a4.width_pt - 210.0 * PT_PER_MM).abs() < 0.01);
        assert!((a4.height_pt - 297.0 * PT_PER_MM).abs() < 0.01);
        let a3 = find_size_preset("a3");
        assert!((a3.width_pt - 297.0 * PT_PER_MM).abs() < 0.01);
        assert!((a3.height_pt - 420.0 * PT_PER_MM).abs() < 0.01);
        let letter = find_size_preset("letter");
        assert!((letter.width_pt - 8.5 * PT_PER_INCH).abs() < 0.01);
        assert!((letter.height_pt - 11.0 * PT_PER_INCH).abs() < 0.01);
        let legal = find_size_preset("legal");
        assert!((legal.height_pt - 14.0 * PT_PER_INCH).abs() < 0.01);
        let tabloid = find_size_preset("tabloid");
        assert!((tabloid.width_pt - 11.0 * PT_PER_INCH).abs() < 0.01);
        assert!((tabloid.height_pt - 17.0 * PT_PER_INCH).abs() < 0.01);
        // The custom entry exists in the dropdown; its static stub is never
        // consulted for dimensions (print_box_size handles it instead).
        assert_eq!(find_size_preset("custom").id, "custom");
        assert_eq!(print_box_size(&PrintExtras::default()), (0.0, 0.0));
    }

    #[test]
    fn page_count_covers_every_photo() {
        assert_eq!(print_page_count(0, 4), 0);
        assert_eq!(print_page_count(1, 4), 1);
        assert_eq!(print_page_count(2, 4), 1);
        assert_eq!(print_page_count(5, 2), 3);
        assert_eq!(print_page_count(9, 4), 3);
    }

    /// A4 portrait in points — the layout math must work for any paper.
    const A4: (f64, f64) = (595.28, 841.89);

    #[test]
    fn page_layout_matches_what_the_printer_will_draw() {
        let mut extras = PrintExtras::default();

        // Full page, one per page: the photo box covers the whole page.
        let placements = page_placements(A4.0, A4.1, &extras);
        assert_eq!(placements.len(), 1);
        assert!((placements[0].width - A4.0).abs() < 0.01);
        assert!((placements[0].height - A4.1).abs() < 0.01);

        // Four per page: a 2 x 2 grid, each box filling its guttered cell.
        extras.per_page = 4;
        let placements = page_placements(A4.0, A4.1, &extras);
        assert_eq!(placements.len(), 4);
        let cell_width = A4.0 / 2.0 - 3.0 * PT_PER_MM;
        let cell_height = A4.1 / 2.0 - 3.0 * PT_PER_MM;
        for placement in &placements {
            assert!((placement.width - cell_width).abs() < 0.01);
            assert!((placement.height - cell_height).abs() < 0.01);
        }

        // A physical size keeps its exact point dimensions when the cell is
        // larger, and stays centred in the page.
        extras.per_page = 1;
        extras.size_id = "wallet".to_string();
        let placements = page_placements(A4.0, A4.1, &extras);
        assert_eq!(placements.len(), 1);
        assert!((placements[0].width - A4.0).abs() < 0.01);
        assert!((placements[0].height - A4.1).abs() < 0.01);
        assert!((placements[0].x + placements[0].width / 2.0 - A4.0 / 2.0).abs() < 0.01);
        assert!((placements[0].y + placements[0].height / 2.0 - A4.1 / 2.0).abs() < 0.01);
    }

    /// Print bounds the render itself, so tone and detail run on the page
    /// raster rather than the full photo: the page is exactly what Export
    /// renders at the same long edge.
    #[test]
    fn print_renders_like_export_at_the_page_bound() {
        let folder = std::env::temp_dir().join(format!("pic-print-bound-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("wide.png");
        let (width, height) = (PRINT_MAX_DIMENSION + 400, 120);
        image::RgbaImage::from_fn(width, height, |x, y| {
            let v = ((x * 7 + y * 13) % 251) as u8;
            image::Rgba([v, v.wrapping_mul(3), 255 - v, 255])
        })
        .save(&path)
        .unwrap();
        let mut recipe = crate::edit::model::EditRecipe::default();
        recipe.contrast = 0.3;
        recipe.sharpen = 0.5;
        recipe.clarity = 0.4;
        let request = PhotoPrintRequest {
            reference: path.to_string_lossy().into_owned(),
            rotation: 0,
            edit_recipe: recipe.encode(),
            source_width: width as i64,
            source_height: height as i64,
            mtime: None,
            size_bytes: None,
            job_name: String::new(),
        };

        let printed = render_for_print(&request, PRINT_MAX_DIMENSION).unwrap();
        let exported = crate::edit::render::render_for_export(
            &request.reference,
            0,
            &request.edit_recipe,
            request.source_width,
            request.source_height,
            PRINT_MAX_DIMENSION,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&folder);

        assert_eq!(printed.width(), PRINT_MAX_DIMENSION);
        assert!(printed == exported, "print must render like Export at the page bound");
    }

    #[test]
    fn custom_sizes_convert_real_millimetres_and_inches() {
        assert!((custom_size_to_pt(100.0, false) - 100.0 * 72.0 / 25.4).abs() < 1e-9);
        assert!((custom_size_to_pt(4.0, true) - 288.0).abs() < 1e-9);
        let a4_width_pt = 210.0 * PT_PER_MM;
        assert!((custom_size_from_pt(a4_width_pt, false) - 210.0).abs() < 1e-9);
        assert!((custom_size_from_pt(288.0, true) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn preview_page_stays_in_range_when_layout_changes() {
        assert_eq!(bounded_preview_page(0, 5, 1), 0);
        assert_eq!(bounded_preview_page(2, 5, 2), 2);
        assert_eq!(bounded_preview_page(4, 5, 4), 1);
        assert_eq!(bounded_preview_page(3, 0, 1), 0);
    }

    #[test]
    fn preview_fits_one_whole_page() {
        let landscape_a4 = (841.89, 595.28);
        let (viewport_width, viewport_height) = (500.0, 420.0);
        let scale = preview_page_scale(viewport_width, viewport_height, landscape_a4);
        // A landscape page is bound by the width, never cut off.
        assert!(landscape_a4.0 * scale <= viewport_width - 2.0 * PREVIEW_MARGIN + 1e-9);
        assert!(landscape_a4.1 * scale <= viewport_height - 2.0 * PREVIEW_MARGIN + 1e-9);
        assert_eq!(preview_page_scale(0.0, 420.0, landscape_a4), 0.0);
    }

    /// The page images of a large selection must not outlive the dialog.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_closed_print_dialog_frees_its_page_images() {
        adw::init().unwrap();
        let window = gtk::Window::new();
        window.set_default_size(1100, 760);
        window.present();
        let surfaces = Rc::new(RefCell::new(vec![print_placeholder_surface(); 3]));
        let (dialog, redraw) = build_print_dialog(
            &Rc::default(),
            surfaces.clone(),
            Rc::new(Cell::new(3)),
            "three.jpg",
            None,
        );
        drop(redraw);
        dialog.present(Some(&window));
        let pump = |done: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !done() && std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
            done()
        };
        assert!(pump(&|| dialog.is_mapped()));
        dialog.force_close();
        let dialog = {
            let weak = dialog.downgrade();
            drop(dialog);
            weak
        };
        assert!(pump(&|| dialog.upgrade().is_none()), "the dialog is kept");
        assert!(pump(&|| Rc::strong_count(&surfaces) == 1), "the images are kept");
    }

    /// The options dialog: header-bar Print as the default, every option
    /// writes the print extras, and Custom shows its size rows.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn print_dialog_options_drive_the_extras_and_preview() {
        fn settle() {
            let start = std::time::Instant::now();
            let context = glib::MainContext::default();
            while start.elapsed() < std::time::Duration::from_millis(350) {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
            let mut result = vec![widget.clone()];
            let mut child = widget.first_child();
            while let Some(next) = child {
                result.extend(descendants(&next));
                child = next.next_sibling();
            }
            result
        }
        adw::init().unwrap();
        let photo = |width, height| {
            build_page_surface(&image::RgbaImage::from_pixel(
                width,
                height,
                image::Rgba([90, 140, 200, 255]),
            ))
            .unwrap()
        };
        let surfaces = Rc::new(vec![photo(300, 200), photo(200, 300), photo(300, 300)]);
        let extras = Rc::new(RefCell::new(PrintExtras::default()));
        let window = gtk::Window::new();
        window.set_default_size(1100, 760);
        window.present();
        let (dialog, _) = build_print_dialog(&extras, Rc::new(RefCell::new((*surfaces).clone())), Rc::new(Cell::new(3)), "three.jpg", None);
        dialog.present(Some(&window));
        settle();

        let root = dialog.upcast_ref::<gtk::Widget>();
        if let Some(path) = std::env::var_os("PIC_PRINT_DIALOG_SNAPSHOT") {
            let snapshot = gtk::Snapshot::new();
            let (width, height) = (root.width(), root.height());
            gtk::WidgetPaintable::new(Some(root)).snapshot(
                &snapshot,
                f64::from(width),
                f64::from(height),
            );
            root.native()
                .and_then(|native| native.renderer())
                .unwrap()
                .render_texture(snapshot.to_node().unwrap(), None)
                .save_to_png(path)
                .unwrap();
        }
        let widgets = descendants(root);
        let print = dialog
            .default_widget()
            .and_downcast::<gtk::Button>()
            .expect("Print is the default widget");
        assert!(print.has_css_class("suggested-action"));
        assert!(print.is_drawable(), "Print must be in the header bar");
        let combo = |title: &str| {
            widgets
                .iter()
                .find_map(|widget| {
                    widget
                        .downcast_ref::<adw::ComboRow>()
                        .filter(|row| row.title() == title)
                        .cloned()
                })
                .unwrap_or_else(|| panic!("{title} row missing"))
        };
        let caption = || {
            descendants(root)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                .map(|label| label.text().to_string())
                .find(|text| text.contains("pages · "))
                .expect("preview caption missing")
        };
        assert!(caption().starts_with("3 pages · "), "{}", caption());
        let page_label = || {
            descendants(root)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                .map(|label| label.text().to_string())
                .find(|text| text.starts_with("Page "))
                .expect("page counter missing")
        };
        let next = widgets.iter().find_map(|widget| {
            widget.downcast_ref::<gtk::Button>()
                .filter(|button| button.tooltip_text().as_deref() == Some("Next page"))
                .cloned()
        }).expect("next page button missing");
        assert_eq!(page_label(), "Page 1 of 3");
        next.emit_clicked();
        assert_eq!(page_label(), "Page 2 of 3");

        let side_by_side = widgets
            .iter()
            .find_map(|widget| {
                widget
                    .downcast_ref::<adw::ActionRow>()
                    .filter(|row| row.title() == "Side by Side")
                    .cloned()
            })
            .expect("Side by Side layout row missing");
        adw::prelude::ActionRowExt::activate(&side_by_side);
        settle();
        assert_eq!(extras.borrow().per_page, 2);
        assert!(caption().starts_with("2 pages · "), "{}", caption());

        let width_row = widgets
            .iter()
            .find_map(|widget| {
                widget
                    .downcast_ref::<adw::SpinRow>()
                    .filter(|row| row.title() == "Width")
                    .cloned()
            })
            .expect("custom Width row missing");
        assert!(!width_row.is_visible(), "custom rows wait for Custom");
        let custom = SIZE_PRESETS.iter().position(|preset| preset.id == "custom").unwrap();
        combo("Page Size").set_selected(custom as u32);
        settle();
        assert!(width_row.is_drawable());
        width_row.set_value(100.0);
        settle();
        assert_eq!(extras.borrow().size_id, "custom");
        assert!((extras.borrow().custom_width_pt - 100.0 * PT_PER_MM).abs() < 0.01);

        dialog.close();
        settle();
        window.close();
        settle();
    }
}
