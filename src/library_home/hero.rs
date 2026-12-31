//! The Library Hero in blocks: which cached previews Home's hero shows, and
//! where. (`comb.rs` is the honeycomb; `mosaic.rs` shows both.) A cinematic (about 16:9 or wider) photo fills the hero on its
//! own; otherwise up to three photos share it side by side. Every
//! photo keeps its proportions: it is scaled to cover its area and cropped,
//! never stretched, padded or blurred.
//!
//! Selection order: the pinned photos (Set as Hero), then the
//! Library Hero album, then the automatic library choice. Only photos with
//! a cached preview take part, so missing, offline and corrupt files drop
//! out without a decode.

use super::mosaic::{Place, Rect, Shape};

/// Aspect ratios shown as a single cinematic photo: 16:10 up to a mild
/// panorama. 16:9 sits in the middle.
const CINEMATIC_ASPECT: std::ops::RangeInclusive<f64> = 1.6..=2.8;

/// Where the photographs start, as a fraction of the hero width, at the
/// least. Left of it is plain page colour behind the logo, title and buttons.
const PHOTO_START: f64 = 0.38;
/// Clear space between the text block and the photographs.
const TEXT_GAP: f64 = 40.0;
/// The photographs keep at least this share of the hero width.
const PHOTO_MIN_SHARE: f64 = 0.40;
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
    // The user's choice is shown as it is: one photo alone (cropped to
    // fill, whatever its shape), two or three side by side. The library
    // never tops it up.
    if !pinned.is_empty() {
        return collage(&[&pinned]);
    }
    let album = unique(album);
    if (1..=3).contains(&album.len()) {
        return collage(&[&album]);
    }
    // A larger album: a cinematic photo alone, else three of its photos
    // (the sample is already in Shuffle Hero order).
    if let Some(wide) = album.iter().find(|candidate| candidate.cinematic()) {
        return Composition::Single(wide.id);
    }
    if !album.is_empty() {
        return collage(&[&album]);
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

/// The candidates in their order, each once.
pub(super) fn unique(candidates: &[Candidate]) -> Vec<Candidate> {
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

/// Where the photo block starts in a hero `width` wide whose text block
/// (logo, title, buttons) ends at `text_right`: clear of the text, but
/// never so far right that the photographs get less than 40% of the hero.
pub(super) fn photo_start(width: f64, text_right: f64) -> f64 {
    (width * PHOTO_START)
        .max(text_right + TEXT_GAP)
        .min(width * (1.0 - PHOTO_MIN_SHARE))
        .round()
}

/// The photo areas of a hero `width` × `height` for `count` photos from
/// `start`, primary photo first: it takes the middle of three (fully visible,
/// centred) or the right of two. A single photo takes one rectangle; a collage
/// splits it with straight vertical dividers, on whole pixels so each gap is
/// crisp.
pub(super) fn places(width: f64, height: f64, count: usize, start: f64) -> Vec<Place> {
    let edges: Vec<f64> = (0..=count)
        .map(|index| (start + (width - start) * index as f64 / count.max(1) as f64).round())
        .collect();
    let half_gap = GAP / 2.0;
    let place = |index: usize| {
        let (first, last) = (index == 0, index + 1 == count);
        let left = edges[index] + if first { 0.0 } else { half_gap };
        let right = edges[index + 1] - if last { 0.0 } else { half_gap };
        let tile = Rect::new(left, 0.0, (right - left).max(1.0), height);
        Place {
            tile,
            photo: tile,
            shape: Shape::Block { first, last },
        }
    };
    let order = match count {
        3 => vec![1, 0, 2],
        2 => vec![1, 0],
        _ => (0..count).collect(),
    };
    order.into_iter().map(place).collect()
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
    fn two_pinned_photos_show_two_without_filler() {
        let pinned = [photo(1, PORTRAIT), photo(2, CLASSIC)];
        let album = [photo(2, CLASSIC), photo(5, CLASSIC)];
        let library = [photo(9, CLASSIC)];
        assert_eq!(
            compose(&pinned, &album, &library, 0),
            Composition::Collage(vec![1, 2])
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
    fn a_small_album_shows_exactly_its_photos() {
        let library = [photo(9, WIDE), photo(8, CLASSIC)];
        let two = [photo(1, CLASSIC), photo(2, WIDE)];
        assert_eq!(
            compose(&[], &two, &library, 0),
            Composition::Collage(vec![1, 2])
        );
        let three = [photo(1, CLASSIC), photo(2, WIDE), photo(3, PORTRAIT)];
        assert_eq!(
            compose(&[], &three, &library, 0),
            Composition::Collage(vec![1, 2, 3])
        );
    }

    #[test]
    fn a_larger_album_prefers_a_cinematic_photo_then_three_of_its_own() {
        let library = [photo(9, WIDE)];
        let wide = [
            photo(1, CLASSIC),
            photo(2, PORTRAIT),
            photo(3, CLASSIC),
            photo(4, WIDE),
        ];
        assert_eq!(compose(&[], &wide, &library, 0), Composition::Single(4));
        let narrow = [
            photo(1, CLASSIC),
            photo(2, PORTRAIT),
            photo(3, CLASSIC),
            photo(5, 1.0),
        ];
        assert_eq!(
            compose(&[], &narrow, &library, 0),
            Composition::Collage(vec![1, 2, 3])
        );
    }

    #[test]
    fn a_one_photo_album_stands_alone_whatever_its_shape() {
        let album = [photo(1, CLASSIC)];
        let library = [photo(7, WIDE), photo(8, 1.0)];
        assert_eq!(compose(&[], &album, &library, 0), Composition::Single(1));
    }

    #[test]
    fn a_two_photo_album_is_not_topped_up_from_the_library() {
        let album = [photo(1, PORTRAIT), photo(2, CLASSIC)];
        let library = [photo(1, PORTRAIT), photo(7, CLASSIC), photo(8, 1.0)];
        assert_eq!(
            compose(&[], &album, &library, 0),
            Composition::Collage(vec![1, 2])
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
    fn blocks_cover_the_photo_side_without_overlap() {
        let (w, h) = (1200.0, 340.0);
        assert!(places(w, h, 0, 456.0).is_empty());
        for count in 1..=3 {
            let start = photo_start(w, 0.0);
            let primary_first = places(w, h, count, start);
            assert_eq!(primary_first.len(), count);
            let mut areas = primary_first.clone();
            areas.sort_by(|a, b| a.tile.x.total_cmp(&b.tile.x));
            assert_eq!(areas[0].tile.x, start);
            assert_eq!(areas[count - 1].tile.right(), w, "reaches the right edge");
            for (index, area) in areas.iter().enumerate() {
                assert_eq!((area.tile.y, area.tile.height), (0.0, h));
                assert_eq!(area.photo, area.tile, "every block has its own photo");
                let (first, last) = (index == 0, index + 1 == count);
                assert_eq!(
                    area.shape,
                    Shape::Block { first, last },
                    "one rounded block"
                );
            }
            for pair in areas.windows(2) {
                assert_eq!(pair[1].tile.x - pair[0].tile.right(), GAP);
                assert_eq!(pair[1].tile.x, pair[1].tile.x.round(), "on whole pixels");
            }
            let primary = if count == 1 { 0 } else { 1 };
            assert_eq!(primary_first[0], areas[primary]);
        }
        // Narrow windows keep every block.
        for area in places(360.0, 340.0, 3, photo_start(360.0, 300.0)) {
            assert!(area.tile.width > 1.0);
        }
    }

    #[test]
    fn photos_start_clear_of_the_text_and_keep_their_share() {
        assert_eq!(photo_start(1000.0, 0.0), 380.0);
        assert_eq!(photo_start(1000.0, 420.0), 460.0, "40 px after the text");
        assert_eq!(
            photo_start(1000.0, 900.0),
            600.0,
            "photos keep 40% of the hero"
        );
    }
}
