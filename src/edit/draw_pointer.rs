//! **Draw pointer**: the mouse pointer over the photo shows the selected Draw
//! tool, made from that tool's own icon.
//!
//! Pen, Highlighter and Eraser are the icon itself, working with its tip. The
//! shapes are a small cross, whose open centre is the exact point, with the
//! shape beside it. Every line is dark with a white rim, so a pointer shows on
//! light and dark photos alike.

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::*;
use std::cell::RefCell;

/// The square a pointer is designed in, at the desktop's normal pointer size.
const SIDE: i32 = 32;
const NORMAL_CURSOR_SIZE: i32 = 24;
const CROSS_CENTRE: (i32, i32) = (10, 10);

const DARK: &str = "#1c1f24";
const LIGHT: &str = "#ffffff";

/// The exact point of `icon`'s pointer, in the design square.
fn hotspot(icon: &str) -> (i32, i32) {
    match icon {
        "draw-pen" => (6, 26),
        "draw-highlighter" => (7, 24),
        "draw-eraser" => (11, 25),
        _ => CROSS_CENTRE,
    }
}

/// The pointer as an SVG, from the shapes inside the tool's own icon.
fn pointer_svg(icon: &str) -> Option<String> {
    let resource = gio::resources_lookup_data(
        &format!("/picrs/icons/{icon}-light.svg"),
        gio::ResourceLookupFlags::NONE,
    )
    .ok()?;
    let source = std::str::from_utf8(&resource).ok()?;
    let svg = &source[source.find("<svg")?..];
    let shapes = &svg[svg.find('>')? + 1..svg.rfind("</svg>")?];

    let art = if hotspot(icon) == CROSS_CENTRE {
        // On half pixels, so the thin lines stay sharp at 100 %.
        let cross = "M10.5 2.5v5M10.5 13.5v5M2.5 10.5h5M13.5 10.5h5";
        format!(
            r#"<path d="{cross}" stroke="{LIGHT}" stroke-width="3"/>
<path d="{cross}" stroke="{DARK}" stroke-width="1"/>
<g transform="translate(15.5 15.5) scale(0.65)">
<g stroke="{LIGHT}" stroke-width="5.6">{shapes}</g>
<g stroke="{DARK}" stroke-width="2.5">{shapes}</g></g>"#
        )
    } else {
        format!(
            r#"<g transform="translate(4 4)">
<g stroke="{LIGHT}" stroke-width="4.5" fill="{LIGHT}">{shapes}</g>
<g stroke="{DARK}" stroke-width="1.8">{shapes}</g></g>"#
        )
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{SIDE}" height="{SIDE}" viewBox="0 0 {SIDE} {SIDE}" fill="none" stroke-linecap="round" stroke-linejoin="round">{art}</svg>"#
    ))
}

/// The pointer's picture, `side` device pixels square.
fn pointer_pixbuf(icon: &str, side: i32) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let svg = glib::Bytes::from_owned(pointer_svg(icon)?.into_bytes());
    gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &gio::MemoryInputStream::from_bytes(&svg),
        side,
        side,
        true,
        gio::Cancellable::NONE,
    )
    .ok()
}

fn pointer_texture(icon: &str, side: i32) -> Option<gdk::Texture> {
    #[allow(deprecated)]
    pointer_pixbuf(icon, side).map(|pixbuf| gdk::Texture::for_pixbuf(&pixbuf))
}

/// The pointer for the Draw tool with this icon (`draw-pen`, ...). `fallback`
/// names the standard cursor used if the picture cannot be made.
pub(super) fn cursor(icon: &'static str, fallback: &str) -> Option<gdk::Cursor> {
    thread_local! {
        static MADE: RefCell<Vec<(&'static str, gdk::Cursor)>> = const { RefCell::new(Vec::new()) };
    }
    let made = MADE.with_borrow(|made| {
        made.iter()
            .find(|(name, _)| *name == icon)
            .map(|(_, cursor)| cursor.clone())
    });
    if made.is_some() {
        return made;
    }
    let standard = gdk::Cursor::from_name(fallback, None);
    let cursor = scaled::cursor(icon, standard.as_ref()).or_else(|| {
        let (x, y) = hotspot(icon);
        let texture = pointer_texture(icon, SIDE)?;
        Some(gdk::Cursor::from_texture(&texture, x, y, standard.as_ref()))
    });
    let Some(cursor) = cursor else {
        return standard;
    };
    MADE.with_borrow_mut(|made| made.push((icon, cursor.clone())));
    Some(cursor)
}

/// A pointer drawn at the screen's scale and the desktop's pointer size.
/// GTK has this since 4.16; PIC also runs on 4.14 (Ubuntu 24.04), so the
/// function is looked up at run time instead of linked.
#[cfg(unix)]
mod scaled {
    use super::*;
    use std::ffi::{c_double, c_int};

    type NewFromCallback = unsafe extern "C" fn(
        gdk::ffi::GdkCursorGetTextureCallback,
        glib::ffi::gpointer,
        glib::ffi::GDestroyNotify,
        *mut gdk::ffi::GdkCursor,
    ) -> *mut gdk::ffi::GdkCursor;

    unsafe extern "C" fn draw(
        _cursor: *mut gdk::ffi::GdkCursor,
        cursor_size: c_int,
        scale: c_double,
        width: *mut c_int,
        height: *mut c_int,
        hotspot_x: *mut c_int,
        hotspot_y: *mut c_int,
        icon: glib::ffi::gpointer,
    ) -> *mut gdk::ffi::GdkTexture {
        let icon = *(icon as *const &'static str);
        let size = f64::from(cursor_size.max(1)) / f64::from(NORMAL_CURSOR_SIZE);
        let scaled = |value: i32| (f64::from(value) * size).round() as i32;
        let side = scaled(SIDE);
        let (x, y) = hotspot(icon);
        *width = side;
        *height = side;
        *hotspot_x = scaled(x);
        *hotspot_y = scaled(y);
        // GTK owns the returned texture; null makes it use the fallback.
        pointer_texture(icon, (f64::from(side) * scale).round() as i32).to_glib_full()
    }

    unsafe extern "C" fn free_icon(icon: glib::ffi::gpointer) {
        drop(Box::from_raw(icon as *mut &'static str));
    }

    pub(super) fn cursor(
        icon: &'static str,
        fallback: Option<&gdk::Cursor>,
    ) -> Option<gdk::Cursor> {
        let program = libloading::os::unix::Library::this();
        // SAFETY: the signature is the one in GTK's gdkcursor.h; GTK stays
        // loaded for the whole run, and frees `icon` with the cursor.
        unsafe {
            let new = program
                .get::<NewFromCallback>(b"gdk_cursor_new_from_callback\0")
                .ok()?;
            from_glib_full(new(
                Some(draw),
                Box::into_raw(Box::new(icon)) as glib::ffi::gpointer,
                Some(free_icon),
                fallback.to_glib_none().0,
            ))
        }
    }
}

#[cfg(not(unix))]
mod scaled {
    use super::*;

    pub(super) fn cursor(_: &'static str, _: Option<&gdk::Cursor>) -> Option<gdk::Cursor> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `PIC_DRAW_POINTER_DIR=<dir>` also saves the pictures, to look at.
    #[test]
    fn every_tool_has_its_own_pointer_for_light_and_dark_photos() {
        crate::register_bundled_icons();
        let mut seen: Vec<(&str, Vec<u8>)> = Vec::new();
        for icon in [
            "draw-pen",
            "draw-highlighter",
            "draw-eraser",
            "draw-line",
            "draw-arrow",
            "draw-rectangle",
            "draw-ellipse",
            "draw-triangle",
            "draw-hexagon",
        ] {
            let picture = pointer_pixbuf(icon, 2 * SIDE).expect(icon);
            assert_eq!((picture.width(), picture.height()), (2 * SIDE, 2 * SIDE));
            if let Some(dir) = std::env::var_os("PIC_DRAW_POINTER_DIR") {
                let file = std::path::Path::new(&dir).join(format!("{icon}.png"));
                picture.savev(file, "png", &[]).unwrap();
            }
            let pixels = picture.read_pixel_bytes().to_vec();
            let solid = |light: bool| {
                pixels.chunks_exact(4).any(|p| {
                    p[3] == 255 && p[..3].iter().all(|&c| if light { c > 240 } else { c < 60 })
                })
            };
            assert!(solid(true) && solid(false), "{icon} needs light and dark");
            for (other, theirs) in &seen {
                assert!(*theirs != pixels, "{icon} looks like {other}");
            }
            seen.push((icon, pixels));
        }
    }
}
