//! Colours of the lines the editor draws over the photo round what is chosen:
//! a text or image overlay, a drawing, and the box dragged to choose several.
//! They are named in `src/css/base.css`, so a theme can change them.

use gtk4 as gtk;
use gtk4::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct FrameColours {
    pub line: gtk::gdk::RGBA,
    /// A second colour under or between the line, for a theme whose line needs
    /// it to show on any photo. None in themes that do not name one.
    pub edge: Option<gtk::gdk::RGBA>,
}

impl FrameColours {
    /// Round a text or image overlay.
    pub fn overlay(widget: &impl IsA<gtk::Widget>) -> Self {
        Self::named(
            widget,
            "pic_overlay_frame",
            gtk::gdk::RGBA::new(0.25, 0.62, 1.0, 0.95),
        )
    }

    /// The dashed lines: round a drawing, and the box dragged to choose.
    pub fn dashed(widget: &impl IsA<gtk::Widget>) -> Self {
        Self::named(
            widget,
            "pic_dashed_frame",
            gtk::gdk::RGBA::new(0.2, 0.55, 1.0, 0.95),
        )
    }

    fn named(widget: &impl IsA<gtk::Widget>, line: &str, fallback: gtk::gdk::RGBA) -> Self {
        #[allow(deprecated)] // Theme colour lookup has no GTK 4.12 replacement.
        let (line, edge) = {
            let style = widget.as_ref().style_context();
            (
                style.lookup_color(line),
                style.lookup_color("pic_frame_edge"),
            )
        };
        Self {
            line: line.unwrap_or(fallback),
            edge: edge.filter(|edge| edge.alpha() > 0.0),
        }
    }

    /// Strokes the current path as a thin dashed line, over a solid edge line
    /// when the theme has one.
    pub fn stroke_dashed(&self, cr: &gtk::cairo::Context) {
        cr.set_line_width(1.0);
        if let Some(edge) = self.edge {
            set_source(cr, edge, edge.alpha());
            let _ = cr.stroke_preserve();
        }
        set_source(cr, self.line, self.line.alpha());
        cr.set_dash(&[4.0, 3.0], 0.0);
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }
}

pub(super) fn set_source(cr: &gtk::cairo::Context, colour: gtk::gdk::RGBA, alpha: f32) {
    cr.set_source_rgba(
        colour.red().into(),
        colour.green().into(),
        colour.blue().into(),
        alpha.into(),
    );
}
