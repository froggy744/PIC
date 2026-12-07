//! The Library Hero: which cached previews Home's hero shows, and how they
//! are drawn. A cinematic (about 16:9 or wider) photo fills the hero on its
//! own; otherwise up to three photos share it side by side. Every
//! photo keeps its proportions: it is scaled to cover its area and cropped,
//! never stretched, padded or blurred.
//!
//! Selection order: the pinned photos (Set as Hero, Pin Hero), then the
//! Library Hero album, then the automatic library choice. Only photos with
//! a cached preview take part, so missing, offline and corrupt files drop
//! out without a decode.

use gtk::gdk::prelude::GdkCairoContextExt;
use gtk4 as gtk;

/// Aspect ratios shown as a single cinematic photo: 16:10 up to a mild
/// panorama. 16:9 sits in the middle.
const CINEMATIC_ASPECT: std::ops::RangeInclusive<f64> = 1.6..=2.8;

/// Where the photographs start, as a fraction of the hero width, with a
/// straight edge. Left of it is plain page colour behind the logo, title
/// and buttons.
const PHOTO_START: f64 = 0.38;
/// Gap between collage panels: a thin vertical line of page colour, so it
/// follows the theme.
const GAP: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Candidate {
    pub id: i64,
    /// Width over height of the cached (oriented) preview.
    pub aspect: f64,
    pub favorite: bool,
    /// False for previews the automatic choice avoids (a strong colour cast).
    pub clean: bool,
    pub pixels: i64,
}

impl Candidate {
    fn cinematic(&self) -> bool {
        CINEMATIC_ASPECT.contains(&self.aspect)
    }

    /// Automatic ranking: clean previews, then landscape suitability, then
    /// favourites, then closeness to 16:9, then resolution.
    fn score(&self) -> (bool, u8, bool, i64, i64) {
        let suitability = if self.cinematic() {
            3
        } else if self.aspect >= 1.3 {
            2
        } else if self.aspect >= 1.0 {
            1
        } else {
            0
        };
        (
            self.clean,
            suitability,
            self.favorite,
            -((self.aspect - 16.0 / 9.0).abs() * 1000.0) as i64,
            self.pixels,
        )
    }
}

/// What the hero shows. Collage ids are primary first, two or three of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Composition {
    Empty,
    Single(i64),
    Collage(Vec<i64>),
}

impl Composition {
    pub fn ids(&self) -> Vec<i64> {
        match self {
            Self::Empty => Vec::new(),
            Self::Single(id) => vec![*id],
            Self::Collage(ids) => ids.clone(),
        }
    }
}

/// Choose the hero. `pinned` and `album` keep their given order (the album
/// sample is already in Shuffle Hero order); `library` is ranked here and
/// rotated by `shuffle`.
pub(super) fn compose(
    pinned: &[Candidate],
    album: &[Candidate],
    library: &[Candidate],
    shuffle: u64,
) -> Composition {
    let mut ranked: Vec<Candidate> = Vec::new();
    for candidate in library {
        if !ranked.iter().any(|known| known.id == candidate.id) {
            ranked.push(*candidate);
        }
    }
    ranked.sort_by(|a, b| b.score().cmp(&a.score()));
    if !ranked.is_empty() {
        let turn = (shuffle % ranked.len() as u64) as usize;
        ranked.rotate_left(turn);
    }

    let pinned = unique(pinned);
    // One chosen photo always stands alone, whatever its shape (cropped to
    // fill); the library only tops up a choice of two.
    if let [only] = pinned.as_slice() {
        return Composition::Single(only.id);
    }
    if !pinned.is_empty() {
        return collage(&[&pinned, &unique(album), &ranked]);
    }
    let album = unique(album);
    if let Some(wide) = album.iter().find(|candidate| candidate.cinematic()) {
        return Composition::Single(wide.id);
    }
    if let [only] = album.as_slice() {
        return Composition::Single(only.id);
    }
    if !album.is_empty() {
        return collage(&[&album, &ranked]);
    }
    if let Some(wide) = ranked
        .iter()
        .find(|candidate| candidate.cinematic() && candidate.clean)
    {
        return Composition::Single(wide.id);
    }
    // No cinematic photo: three photos, clean previews first.
    let (clean, cast): (Vec<_>, Vec<_>) = ranked.iter().partition(|candidate| candidate.clean);
    collage(&[&clean, &cast])
}

fn unique(candidates: &[Candidate]) -> Vec<Candidate> {
    let mut seen = Vec::new();
    for candidate in candidates {
        if !seen
            .iter()
            .any(|known: &Candidate| known.id == candidate.id)
        {
            seen.push(*candidate);
        }
    }
    seen
}

/// Up to three distinct photos from the sources in order. One photo that
/// is not cinematic still fills the hero on its own, cropped.
fn collage(sources: &[&[Candidate]]) -> Composition {
    let mut ids = Vec::new();
    for candidate in sources.iter().flat_map(|source| source.iter()) {
        if !ids.contains(&candidate.id) {
            ids.push(candidate.id);
        }
        if ids.len() == 3 {
            break;
        }
    }
    match ids.len() {
        0 => Composition::Empty,
        1 => Composition::Single(ids[0]),
        _ => Composition::Collage(ids),
    }
}

/// A convex panel: top-left, top-right, bottom-right, bottom-left.
pub(super) type Panel = [(f64, f64); 4];

/// The photo areas of a hero `width` × `height` for `count` photos, in
/// drawing order left to right. A single photo takes one rectangle; a
/// collage splits the right side with straight vertical dividers, on whole
/// pixels so each gap is crisp.
pub(super) fn panels(width: f64, height: f64, count: usize) -> Vec<Panel> {
    if count <= 1 {
        let x = (width * PHOTO_START).round();
        return vec![[(x, 0.0), (width, 0.0), (width, height), (x, height)]];
    }
    let start = (width * PHOTO_START).round();
    // Equal panels: nothing covers any of them.
    let edges: Vec<f64> = (0..=count)
        .map(|index| (start + (width - start) * index as f64 / count as f64).round())
        .collect();
    let half_gap = GAP / 2.0;
    (0..count)
        .map(|index| {
            let left = if index == 0 {
                start
            } else {
                edges[index] + half_gap
            };
            let right = if index + 1 == count {
                width
            } else {
                edges[index + 1] - half_gap
            };
            [(left, 0.0), (right, 0.0), (right, height), (left, height)]
        })
        .collect()
}

/// Panel order for a collage: the primary photo takes the middle of three
/// (fully visible, centred) or the right of two.
pub(super) fn panel_order(count: usize) -> Vec<usize> {
    match count {
        3 => vec![1, 0, 2],
        2 => vec![1, 0],
        _ => (0..count).collect(),
    }
}

/// Paint the photos (primary first) into the hero. The page colour fills
/// the rest and the collage gaps.
pub(super) fn draw(
    cr: &gtk::cairo::Context,
    width: f64,
    height: f64,
    page: (f64, f64, f64),
    photos: &[gtk::gdk_pixbuf::Pixbuf],
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    cr.set_source_rgb(page.0, page.1, page.2);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();
    if photos.is_empty() {
        return;
    }
    let areas = panels(width, height, photos.len());
    let order = panel_order(photos.len());
    for (area, photo_index) in areas.iter().zip(order) {
        let Some(pixbuf) = photos.get(photo_index) else {
            continue;
        };
        draw_cover(cr, area, pixbuf);
    }
}

/// Scale the photo to cover the panel's bounding box, centred, and clip it
/// to the panel. Proportions are kept; the overflow is cropped.
fn draw_cover(cr: &gtk::cairo::Context, panel: &Panel, pixbuf: &gtk::gdk_pixbuf::Pixbuf) {
    let (iw, ih) = (f64::from(pixbuf.width()), f64::from(pixbuf.height()));
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let left = panel.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let right = panel.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let top = panel.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let bottom = panel.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let (bw, bh) = (right - left, bottom - top);
    if bw <= 0.0 || bh <= 0.0 {
        return;
    }
    let scale = (bw / iw).max(bh / ih);
    let (dw, dh) = (iw * scale, ih * scale);
    if cr.save().is_err() {
        return;
    }
    cr.move_to(panel[0].0, panel[0].1);
    for point in &panel[1..] {
        cr.line_to(point.0, point.1);
    }
    cr.close_path();
    cr.clip();
    cr.translate(left + (bw - dw) / 2.0, top + (bh - dh) / 2.0);
    cr.scale(scale, scale);
    cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
    let source = cr.source();
    source.set_filter(gtk::cairo::Filter::Good);
    // Sample past the photo's edge as the edge itself: no dark fringe where
    // the scaled photo meets the clip.
    source.set_extend(gtk::cairo::Extend::Pad);
    cr.paint().ok();
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64, aspect: f64) -> Candidate {
        Candidate {
            id,
            aspect,
            favorite: false,
            clean: true,
            pixels: 640 * 360,
        }
    }

    const WIDE: f64 = 16.0 / 9.0;
    const PORTRAIT: f64 = 9.0 / 16.0;
    const CLASSIC: f64 = 4.0 / 3.0;

    #[test]
    fn a_pinned_cinematic_photo_stands_alone() {
        let library = [photo(9, WIDE)];
        assert_eq!(
            compose(&[photo(1, WIDE)], &[], &library, 0),
            Composition::Single(1)
        );
    }

    #[test]
    fn one_pinned_photo_stands_alone_whatever_its_shape() {
        let album = [photo(5, CLASSIC), photo(1, PORTRAIT)];
        let library = [photo(9, WIDE)];
        assert_eq!(
            compose(&[photo(1, PORTRAIT)], &album, &library, 0),
            Composition::Single(1)
        );
    }

    #[test]
    fn two_pinned_photos_are_topped_up_from_album_then_library() {
        let pinned = [photo(1, PORTRAIT), photo(2, CLASSIC)];
        let album = [photo(2, CLASSIC), photo(5, CLASSIC)];
        let library = [photo(9, CLASSIC)];
        assert_eq!(
            compose(&pinned, &album, &library, 0),
            Composition::Collage(vec![1, 2, 5])
        );
    }

    #[test]
    fn a_pinned_composition_keeps_its_photos() {
        let pinned = [photo(3, WIDE), photo(2, CLASSIC), photo(1, PORTRAIT)];
        assert_eq!(
            compose(&pinned, &[], &[photo(9, WIDE)], 0),
            Composition::Collage(vec![3, 2, 1])
        );
    }

    #[test]
    fn the_album_prefers_its_cinematic_photos() {
        let album = [photo(1, CLASSIC), photo(2, WIDE)];
        assert_eq!(
            compose(&[], &album, &[photo(9, WIDE)], 0),
            Composition::Single(2)
        );
    }

    #[test]
    fn a_one_photo_album_stands_alone_whatever_its_shape() {
        let album = [photo(1, CLASSIC)];
        let library = [photo(7, WIDE), photo(8, 1.0)];
        assert_eq!(compose(&[], &album, &library, 0), Composition::Single(1));
    }

    #[test]
    fn a_two_photo_album_without_cinematic_photos_is_topped_up_from_the_library() {
        let album = [photo(1, PORTRAIT), photo(2, CLASSIC)];
        let library = [photo(1, PORTRAIT), photo(7, CLASSIC), photo(8, 1.0)];
        assert_eq!(
            compose(&[], &album, &library, 0),
            Composition::Collage(vec![1, 2, 7])
        );
    }

    #[test]
    fn an_empty_album_uses_the_automatic_library_choice() {
        let mut favourite = photo(4, WIDE);
        favourite.favorite = true;
        let library = [photo(3, CLASSIC), photo(5, WIDE), favourite];
        assert_eq!(compose(&[], &[], &library, 0), Composition::Single(4));
        // Shuffle Hero moves to another photo.
        assert_ne!(compose(&[], &[], &library, 1), Composition::Single(4));
    }

    #[test]
    fn without_cinematic_photos_three_distinct_photos_share_the_hero() {
        let library = [
            photo(1, PORTRAIT),
            photo(2, CLASSIC),
            photo(2, CLASSIC),
            photo(3, 1.0),
        ];
        let Composition::Collage(ids) = compose(&[], &[], &library, 0) else {
            panic!()
        };
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(sorted, vec![1, 2, 3]);
    }

    #[test]
    fn few_photos_still_fill_the_hero() {
        assert_eq!(compose(&[], &[], &[], 0), Composition::Empty);
        assert_eq!(
            compose(&[], &[], &[photo(1, PORTRAIT)], 0),
            Composition::Single(1)
        );
        assert_eq!(
            compose(&[], &[], &[photo(1, PORTRAIT), photo(2, CLASSIC)], 0)
                .ids()
                .len(),
            2
        );
    }

    #[test]
    fn panels_cover_the_photo_side_without_overlap() {
        let (w, h) = (1200.0, 340.0);
        let single = panels(w, h, 1);
        assert_eq!(single[0][1], (w, 0.0));
        assert_eq!(single[0][2], (w, h));
        for count in [2, 3] {
            let areas = panels(w, h, count);
            assert_eq!(areas.len(), count);
            assert_eq!(
                areas[count - 1][1].0,
                w,
                "last panel reaches the right edge"
            );
            for pair in areas.windows(2) {
                // Parallel dividers with a constant gap at top and bottom.
                let top_gap = pair[1][0].0 - pair[0][1].0;
                let bottom_gap = pair[1][3].0 - pair[0][2].0;
                assert!((top_gap - GAP).abs() < 1e-9 && (bottom_gap - GAP).abs() < 1e-9);
                assert_eq!(pair[0][1].0, pair[0][2].0, "dividers are vertical");
                assert_eq!(pair[0][1].0, pair[0][1].0.round(), "on whole pixels");
            }
            for area in &areas {
                assert!(
                    area[1].0 > area[0].0 && area[2].0 > area[3].0,
                    "panels are not inverted"
                );
            }
        }
        // Narrow windows keep every panel non-empty.
        for area in panels(360.0, 340.0, 3) {
            assert!(area[1].0 > area[0].0 && area[2].0 > area[3].0);
        }
    }

    fn solid(rgb: [u8; 3], width: i32, height: i32) -> gtk::gdk_pixbuf::Pixbuf {
        let pixbuf =
            gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, width, height)
                .unwrap();
        pixbuf.fill(u32::from_be_bytes([rgb[0], rgb[1], rgb[2], 255]));
        pixbuf
    }

    fn render(photos: &[gtk::gdk_pixbuf::Pixbuf]) -> gtk::cairo::ImageSurface {
        let surface =
            gtk::cairo::ImageSurface::create(gtk::cairo::Format::Rgb24, 1000, 340).unwrap();
        {
            let cr = gtk::cairo::Context::new(&surface).unwrap();
            draw(&cr, 1000.0, 340.0, (0.0, 0.0, 0.0), photos);
        }
        surface
    }

    fn pixel(surface: &mut gtk::cairo::ImageSurface, x: i32, y: i32) -> [u8; 3] {
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let at = y as usize * stride + x as usize * 4;
        // Rgb24 is native-endian xRGB.
        [data[at + 2], data[at + 1], data[at]]
    }

    #[test]
    fn drawing_fills_the_photo_side_without_padding() {
        const RED: [u8; 3] = [200, 0, 0];
        const GREEN: [u8; 3] = [0, 200, 0];
        const BLUE: [u8; 3] = [0, 0, 200];
        const PAGE: [u8; 3] = [0, 0, 0];
        // A portrait photo in the single area is cropped to cover it.
        let mut single = render(&[solid(RED, 90, 160)]);
        for (x, y) in [(390, 0), (999, 0), (999, 339), (650, 170)] {
            assert_eq!(pixel(&mut single, x, y), RED, "({x},{y})");
        }
        assert_eq!(
            pixel(&mut single, 200, 170),
            PAGE,
            "text side stays page colour"
        );
        // Collage: primary (red) in the middle panel, every panel corner-filled.
        let photos = [
            solid(RED, 90, 160),
            solid(GREEN, 160, 90),
            solid(BLUE, 120, 90),
        ];
        let mut collage = render(&photos);
        let areas = panels(1000.0, 340.0, 3);
        let expected = [GREEN, RED, BLUE];
        for (area, colour) in areas.iter().zip(expected) {
            for (x, y) in [
                ((area[0].0 + area[1].0) / 2.0, 2.0),
                ((area[2].0 + area[3].0) / 2.0, 337.0),
                ((area[0].0 + area[1].0 + area[2].0 + area[3].0) / 4.0, 170.0),
            ] {
                assert_eq!(pixel(&mut collage, x as i32, y as i32), colour, "({x},{y})");
            }
        }
        // The gap between panels is page colour.
        let gap = ((areas[0][1].0 + areas[1][0].0) / 2.0) as i32;
        assert_eq!(pixel(&mut collage, gap, 1), PAGE);
        render(&photos[..2]);
    }
}
