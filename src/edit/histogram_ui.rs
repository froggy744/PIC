// Editor fragment included by editor.rs: the histogram strip at the top of
// the Colour and Detail tabs, and the clipping marks. It shows the edited photo's levels, and under them how much
// of the photo is clipped: shadows that are pure black, highlights that are
// pure white, and in which colours.

use super::photo_proxy::{Clipping, Histogram};

const HISTOGRAM_STRIP_HEIGHT: i32 = 40;

/// Fill the levels of every colour. With one colour `shown` the others lie
/// faintly behind it, outlined, so its curve can be lined up with them.
fn fill_histogram(
    cr: &gtk::cairo::Context,
    graph: CurveGraph,
    histogram: &Histogram,
    shown: CurveChannel,
) {
    let (left, bottom) = graph.to_widget(0.0, 0.0);
    let (right, _) = graph.to_widget(1.0, 0.0);
    let heights = histogram.heights();
    let mut colours: Vec<_> = heights.iter().zip(&CurveChannel::EACH[1..]).collect();
    colours.sort_by_key(|(_, channel)| **channel == shown);
    for (heights, channel) in colours {
        let behind = shown != CurveChannel::All && shown != *channel;
        cr.move_to(left, bottom);
        for (level, height) in heights.iter().enumerate() {
            let (x, y) = graph.to_widget(level as f32 / 255.0, *height);
            cr.line_to(x, y);
        }
        cr.line_to(right, bottom);
        cr.close_path();
        let (r, g, b) = channel_colour(*channel).unwrap_or_default();
        if behind {
            cr.set_source_rgba(r, g, b, 0.12);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r, g, b, 0.5);
            cr.set_line_width(1.0);
            // Pointed corners would stick out below the floor.
            cr.set_line_join(gtk::cairo::LineJoin::Bevel);
            let _ = cr.stroke();
        } else {
            cr.set_source_rgba(r, g, b, 0.38);
            let _ = cr.fill();
        }
    }
}

/// The colour of a clipping mark: that of the clipped colours together (red
/// and green give yellow). `None`, the text colour, when all three clip.
fn clipping_colour(clipping: &Clipping) -> Option<&'static str> {
    match clipping.channels {
        [true, false, false] => Some("#f24d4d"),
        [false, true, false] => Some("#40bf59"),
        [false, false, true] => Some("#598cff"),
        [true, true, false] => Some("#d9b310"),
        [true, false, true] => Some("#d957d9"),
        [false, true, true] => Some("#26b3c2"),
        _ => None,
    }
}

/// Two labels that say how much of the photo is clipped, and what shows them.
/// `named` writes "Shadows" and "Highlights" beside the numbers.
fn clipping_marks(
    named: bool,
) -> (
    gtk::Label,
    gtk::Label,
    impl Fn(Option<&super::photo_proxy::ProxyFrame>) + 'static,
) {
    let mark = |tooltip: &str| {
        let label = gtk::Label::new(None);
        label.add_css_class("editor-clipping");
        label.set_tooltip_text(Some(tooltip));
        label
    };
    let shadows = mark("Pure black: no shadow detail left");
    let highlights = mark("Pure white: no highlight detail left");
    let labels = [&shadows, &highlights].map(|label| label.downgrade());
    let show = move |frame: Option<&super::photo_proxy::ProxyFrame>| {
        let (dark, light) = frame
            .map(|frame| (frame.histogram.shadows, frame.histogram.highlights))
            .unwrap_or_default();
        for (label, clipping, name, arrow) in [
            (&labels[0], dark, "Shadows", "◣"),
            (&labels[1], light, "Highlights", "◢"),
        ] {
            let Some(label) = label.upgrade() else {
                return;
            };
            let arrow = match clipping_colour(&clipping) {
                Some(colour) => format!("<span foreground=\"{colour}\">{arrow}</span>"),
                None => arrow.to_string(),
            };
            let share = format!("{:.1}%", clipping.share * 100.0);
            let spoken = format!("{name} clipped {share}");
            let text = if named {
                format!("{name} {share}")
            } else {
                share
            };
            label.set_markup(&if name == "Shadows" {
                format!("{arrow} {text}")
            } else {
                format!("{text} {arrow}")
            });
            label.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            if clipping.is_on() {
                label.add_css_class("clipped");
            } else {
                label.remove_css_class("clipped");
            }
        }
    };
    show(None);
    (shadows, highlights, show)
}

/// Redraw `graph` and call `arrived` with each new histogram. Nothing is
/// measured while the graph is hidden.
fn watch_histogram(
    graph: &gtk::DrawingArea,
    proxy: &super::photo_proxy::ProxyFeed,
    arrived: impl Fn() + 'static,
) {
    let looking = graph.downgrade();
    let drawn = graph.downgrade();
    proxy.add_viewer(
        move || looking.upgrade().is_some_and(|graph| graph.is_mapped()),
        move || {
            if let Some(graph) = drawn.upgrade() {
                graph.queue_draw();
                arrived();
            }
        },
    );
    let proxy = proxy.clone();
    graph.connect_map(move |_| proxy.refresh());
}

/// The clipping marks in the corners of the curve graph, which is the child of
/// `stage`: dark at the upper left and light at the lower right, as the
/// histogram runs and clear of the curve.
fn add_clipping_corners(stage: &gtk::Overlay, proxy: &super::photo_proxy::ProxyFeed) {
    let (shadows, highlights, show) = clipping_marks(false);
    for (label, side, end) in [
        (&shadows, gtk::Align::Start, gtk::Align::Start),
        (&highlights, gtk::Align::End, gtk::Align::End),
    ] {
        label.set_halign(side);
        label.set_valign(end);
        label.set_margin_top(5);
        label.set_margin_bottom(8);
        label.set_margin_start(8);
        label.set_margin_end(8);
        stage.add_overlay(label);
    }
    let graph = stage.child().and_downcast::<gtk::DrawingArea>();
    let frames = proxy.clone();
    watch_histogram(&graph.expect("a graph"), proxy, move || {
        show(frames.frame().as_deref())
    });
}

/// A low histogram with the clipping under it, at the end of `parent`.
fn histogram_strip(parent: &gtk::Box, proxy: &super::photo_proxy::ProxyFeed) {
    let graph = gtk::DrawingArea::new();
    graph.add_css_class("editor-curve-graph");
    graph.set_content_height(HISTOGRAM_STRIP_HEIGHT);
    graph.set_hexpand(true);
    graph.update_property(&[gtk::accessible::Property::Label("Histogram")]);
    {
        let proxy = proxy.clone();
        graph.set_draw_func(move |_, cr, width, height| {
            if let Some(frame) = proxy.frame() {
                let graph = CurveGraph::of(width, height);
                fill_histogram(cr, graph, &frame.histogram, CurveChannel::All);
            }
        });
    }
    let (shadows, highlights, show) = clipping_marks(true);
    shadows.set_hexpand(true);
    shadows.set_xalign(0.0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&shadows);
    row.append(&highlights);
    let section = gtk::Box::new(gtk::Orientation::Vertical, 4);
    section.append(&graph);
    section.append(&row);
    parent.append(&section);
    let frames = proxy.clone();
    watch_histogram(&graph, proxy, move || show(frames.frame().as_deref()));
}

#[cfg(test)]
mod histogram_strip_tests {
    use super::*;

    #[test]
    #[ignore = "requires a display"]
    fn the_histogram_says_which_colours_are_clipped() {
        gtk::init().unwrap();
        // A quarter pure white; a half where only blue is gone; the rest grey.
        let path = std::env::temp_dir().join(format!("pic-clipping-{}.png", std::process::id()));
        image::RgbImage::from_fn(80, 40, |x, _| match x {
            0..=19 => image::Rgb([255, 255, 255]),
            20..=59 => image::Rgb([200, 120, 0]),
            _ => image::Rgb([120, 120, 120]),
        })
        .save(&path)
        .unwrap();
        let file = path.to_string_lossy().into_owned();
        let proxy = super::super::photo_proxy::ProxyFeed::new(move || {
            Some(super::super::photo_proxy::ProxyRequest {
                path: file.clone(),
                rotation: 0,
                recipe: EditRecipe::default(),
                raw: None,
                source_long_edge: 80,
            })
        });
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        histogram_strip(&parent, &proxy);
        let window = gtk::Window::new();
        window.set_child(Some(&parent));
        window.present();
        let context = glib::MainContext::default();
        for _ in 0..400 {
            while context.pending() {
                context.iteration(false);
            }
            if proxy.frame().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let row = parent
            .last_child()
            .and_then(|content| content.last_child())
            .unwrap();
        let shadows = row.first_child().and_downcast::<gtk::Label>().unwrap();
        let highlights = row.last_child().and_downcast::<gtk::Label>().unwrap();
        assert_eq!(shadows.text(), "◣ Shadows 50.0%");
        assert!(shadows.label().contains("#598cff"), "blue is what is lost");
        assert_eq!(highlights.text(), "Highlights 25.0% ◢");
        assert!(!highlights.label().contains("foreground"), "all colours");
        assert!(shadows.has_css_class("clipped") && highlights.has_css_class("clipped"));
        proxy.close();
        std::fs::remove_file(path).unwrap();
    }
}
