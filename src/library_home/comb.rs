//! The honeycomb of Library Home (issue #327): where its hexagons are for any
//! size of the page, and which photo goes in which. Pure; `mosaic.rs` shows it
//! and `arrange.rs` builds the page round it.
//!
//! The measures are the website's: the comb runs off the top and the right of
//! the page, and its bottom row stays whole.

use super::hero::{unique, Candidate};
use super::mosaic::{Place, Rect, Shape};

/// More hexagons than this stay empty; only a page much taller than wide has
/// them.
pub(super) const MOST_PHOTOS: usize = 28;

/// A page narrower than this has the comb between the text and the cards.
const NARROW: f64 = 760.0;
/// Where the comb starts beside the text, as a part of the page's width.
const START: f64 = 0.47;
/// A hexagon's width as a part of the distance between two in a row.
const FILLED: f64 = 0.957;
/// The distance between two rows, in the same measure.
const ROW: f64 = 0.866_025_403_784_438_6;
/// A band of the comb: rows, and the distance between two photos in a row as
/// a part of the page's width.
const BAND_ROWS: usize = 2;
const BAND_PITCH: f64 = 0.31;

/// The measures of the page round the comb, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Page {
    /// The text and the cards: their left edge and width.
    pub left: f64,
    pub column: f64,
    /// Between two cards, and the width of one.
    pub gap: f64,
    pub card: f64,
    pub region: Region,
}

/// Where the comb is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Region {
    /// Right of the text, from here to the edge, as high as the page.
    Side { left: f64 },
    /// Across the whole page, this high.
    Band { height: f64 },
}

/// `scale` is Home's own for the window's size, `text` the width that the
/// logo, title and buttons need.
pub(super) fn page(width: f64, scale: f64, text: f64) -> Page {
    let px = |base: f64| (base * scale).round();
    let gap = px(14.0);
    let (left, column, region) = if width < NARROW {
        let left = px(24.0);
        let pitch = width * BAND_PITCH;
        let rows = (BAND_ROWS - 1) as f64;
        let height = (hexagon(pitch).1 + rows * pitch * ROW).ceil();
        (left, width - 2.0 * left, Region::Band { height })
    } else {
        let (left, space) = (px(56.0), px(20.0));
        let column = (width * START - left - space).max(text).floor();
        let start = left + column + space;
        (left, column, Region::Side { left: start })
    };
    let card = ((column - 3.0 * gap) / 4.0).min(px(118.0)).max(1.0).floor();
    Page {
        left,
        column,
        gap,
        card,
        region,
    }
}

/// Width and height of a hexagon, on whole pixels.
fn hexagon(pitch: f64) -> (f64, f64) {
    let width = (pitch * FILLED).round().max(1.0);
    (width, card_height(width))
}

/// The height of a hexagon `width` wide.
pub(super) fn card_height(width: f64) -> f64 {
    (width * 2.0 / 3.0_f64.sqrt()).round()
}

/// The hexagons of a comb in an area `width` × `height`: the whole ones in the
/// middle first, as they get the photos the user chose. `spread` lays one photo
/// across all of them.
pub(super) fn places(width: f64, height: f64, region: Region, spread: bool) -> Vec<Place> {
    let (pitch, rows): (f64, Vec<(f64, f64)>) = match region {
        Region::Band { .. } => {
            let pitch = width * BAND_PITCH;
            // Both rows run off both sides.
            let row = |row: usize| {
                let shift = if row % 2 == 0 { -0.75 } else { -0.25 };
                (shift * pitch, row as f64 * pitch * ROW)
            };
            (pitch, (0..BAND_ROWS).map(row).collect())
        }
        Region::Side { left } => {
            let room = (width - left).max(1.0);
            // Half a photo runs off the edge in every other row. A tall page
            // gets larger photos instead of many rows of small ones.
            let columns = if height <= room / 3.5 * ROW * 6.5 {
                3.5
            } else {
                2.5
            };
            let pitch = room / columns;
            let last = height - 0.14 * pitch - hexagon(pitch).1;
            // Every row that shows at all: the page cuts the top one, so no
            // notches stay empty there.
            let above = ((last + hexagon(pitch).1 - 8.0) / (pitch * ROW)).max(0.0) as usize;
            let row = |up: usize| {
                // The website's arrow towards the text: the third row from the
                // bottom reaches out furthest. Zigzag above its five rows.
                let shift = match up.abs_diff(2) {
                    0 => 0.0,
                    away if away % 2 == 1 => 0.5,
                    _ => 1.0,
                };
                (left + shift * pitch, last - up as f64 * pitch * ROW)
            };
            (pitch, (0..=above).map(row).collect())
        }
    };
    let (tile_width, tile_height) = hexagon(pitch);
    let mut tiles = Vec::new();
    for (start, top) in rows {
        for column in 0.. {
            let x = (start + f64::from(column) * pitch).round();
            if x >= width - 4.0 {
                break;
            }
            // Not a sliver.
            if top.round() + tile_height >= 8.0 && x + tile_width >= 8.0 {
                tiles.push(Rect::new(x, top.round(), tile_width, tile_height));
            }
        }
    }
    let all = visible(&tiles, width, height);
    let rank = |tile: &Rect| {
        let whole = tile.x >= 0.0
            && tile.y >= 0.0
            && tile.right() <= width
            && tile.bottom() <= height.max(all.bottom());
        let (x, y) = (
            tile.x + tile.width / 2.0 - all.x - all.width / 2.0,
            tile.y + tile.height / 2.0 - all.y - all.height / 2.0,
        );
        (!whole, x.hypot(y))
    };
    tiles.sort_by(|a, b| {
        let (a, b) = (rank(a), rank(b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    tiles
        .into_iter()
        .map(|tile| Place {
            tile,
            photo: if spread { all } else { tile },
            shape: Shape::Hexagon,
        })
        .collect()
}

/// What is on the page of all hexagons together.
fn visible(tiles: &[Rect], width: f64, height: f64) -> Rect {
    let least = |edge: fn(&Rect) -> f64| tiles.iter().map(edge).fold(f64::INFINITY, f64::min);
    let most = |edge: fn(&Rect) -> f64| tiles.iter().map(edge).fold(0.0, f64::max);
    let (x, y) = (least(|t| t.x).max(0.0), least(|t| t.y).max(0.0));
    let right = most(Rect::right).min(width);
    let bottom = most(Rect::bottom).min(height.max(y + 1.0));
    Rect::new(x, y, (right - x).max(1.0), (bottom - y).max(1.0))
}

/// The photos of the comb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    /// One photo across all hexagons.
    Spread(i64),
    /// One photo in each, in the order of [`places`].
    Each(Vec<i64>),
}

impl Choice {
    pub fn ids(&self) -> Vec<i64> {
        match self {
            Self::Spread(id) => vec![*id],
            Self::Each(ids) => ids.clone(),
        }
    }
}

/// The user's own choice, the pinned photos (Set as Hero) or else the Library
/// Hero album: one photo is spread, several come first and the library fills
/// the other hexagons. No photo comes twice.
pub(super) fn choose(
    pinned: &[Candidate],
    album: &[Candidate],
    library: &[Candidate],
    shuffle: u64,
) -> Choice {
    let mut photos = unique(if pinned.is_empty() { album } else { pinned });
    if let [only] = photos[..] {
        return Choice::Spread(only.id);
    }
    let mut library = unique(library);
    if shuffle != 0 {
        library.sort_by_key(|photo| mixed(photo.id, shuffle));
    }
    // A strong colour cast only when nothing else is left.
    library.sort_by_key(|photo| !photo.clean);
    photos.extend(library);
    let mut ids: Vec<i64> = unique(&photos).iter().map(|photo| photo.id).collect();
    ids.truncate(MOST_PHOTOS);
    Choice::Each(ids)
}

/// Another order for every seed (SplitMix64's last steps).
fn mixed(id: i64, seed: u64) -> u64 {
    let mut mixed = (id as u64).wrapping_add(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64) -> Candidate {
        Candidate {
            id,
            aspect: 1.5,
            favorite: false,
            clean: true,
            pixels: 1,
        }
    }

    fn photos(ids: std::ops::RangeInclusive<i64>) -> Vec<Candidate> {
        ids.map(photo).collect()
    }

    /// Width, height, Home's scale and the width of the text.
    const PAGES: [(f64, f64, f64, f64); 7] = [
        (1667.0, 965.0, 1.485, 507.0),
        (1100.0, 650.0, 1.0, 365.0),
        (800.0, 650.0, 0.75, 365.0),
        (760.0, 1400.0, 0.75, 365.0),
        (3600.0, 1950.0, 1.85, 700.0),
        (2300.0, 600.0, 0.92, 400.0),
        (360.0, 700.0, 0.75, 312.0),
    ];

    #[test]
    fn the_comb_stays_clear_of_the_text_and_no_hexagons_overlap() {
        for (width, height, scale, text) in PAGES {
            let page = page(width, scale, text);
            let height = match page.region {
                Region::Side { .. } => height,
                Region::Band { height } => height,
            };
            let comb = places(width, height, page.region, false);
            let name = format!("{width}x{height}");
            assert!(
                (4..=MOST_PHOTOS).contains(&comb.len()),
                "{name}: {}",
                comb.len()
            );
            assert!(
                4.0 * page.card + 3.0 * page.gap <= page.column,
                "{name}: cards"
            );
            if let Region::Side { left } = page.region {
                assert!(page.column >= text, "{name}: text cut");
                assert!(page.left + page.column < left, "{name}: comb on the text");
                assert!(comb.iter().all(|place| place.tile.x >= left), "{name}");
            }
            for (index, a) in comb.iter().enumerate() {
                assert!(a.tile.bottom() <= height, "{name}: bottom row cut");
                assert!(a.tile.x < width && a.tile.bottom() > 0.0, "{name}: unseen");
                for b in &comb[index + 1..] {
                    let (dx, dy) = (a.tile.x - b.tile.x, a.tile.y - b.tile.y);
                    // Centres at least a hexagon's width apart.
                    assert!(dx.hypot(dy) >= a.tile.width, "{name}: overlap");
                }
            }
        }
    }

    /// The owner's page in a 1920 x 1080 window had four rows and empty
    /// notches at the top.
    #[test]
    fn the_comb_has_the_shape_of_the_website() {
        for (width, height, scale, text) in PAGES {
            let page = page(width, scale, text);
            let Region::Side { left } = page.region else {
                continue;
            };
            let comb = places(width, height, page.region, false);
            let mut rows: Vec<(f64, f64)> = Vec::new();
            for place in &comb {
                match rows.iter_mut().find(|row| row.0 == place.tile.y) {
                    Some(row) => row.1 = row.1.min(place.tile.x),
                    None => rows.push((place.tile.y, place.tile.x)),
                }
            }
            rows.sort_by(|a, b| b.0.total_cmp(&a.0));
            let pitch = comb[0].tile.width / FILLED;
            let shifts = rows.iter().map(|row| (row.1 - left) / pitch);
            for (shift, expected) in shifts.zip([1.0, 0.5, 0.0, 0.5, 1.0]) {
                assert!((shift - expected).abs() < 0.02, "{width}x{height}: {shift}");
            }
            let top = rows.last().unwrap().0;
            assert!(
                top <= 8.0 - comb[0].tile.height + pitch * ROW,
                "{width}x{height}: room for a row"
            );
        }
        let owner = places(1676.0, 974.0, Region::Side { left: 788.0 }, false);
        let rows: std::collections::HashSet<i64> = owner.iter().map(|p| p.tile.y as i64).collect();
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn whole_hexagons_come_first() {
        let comb = places(1667.0, 965.0, Region::Side { left: 783.0 }, false);
        let whole = |place: &Place| place.tile.y >= 0.0 && place.tile.right() <= 1667.0;
        let first_cut = comb.iter().position(|place| !whole(place)).unwrap();
        assert!(first_cut >= 3, "room for three pinned photos");
        assert!(comb[first_cut..].iter().all(|place| !whole(place)));
    }

    #[test]
    fn one_photo_covers_everything_that_is_seen_of_the_comb() {
        let comb = places(1667.0, 965.0, Region::Side { left: 783.0 }, true);
        let photo = comb[0].photo;
        assert!(comb.iter().all(|place| place.photo == photo));
        assert_eq!((photo.x, photo.y, photo.right()), (783.0, 0.0, 1667.0));
        assert!(comb
            .iter()
            .all(|place| place.tile.bottom() <= photo.bottom()));
    }

    #[test]
    fn one_chosen_photo_is_spread_several_are_filled_up() {
        let library = photos(1..=60);
        let only = [photo(70)];
        assert_eq!(
            choose(&only, &photos(80..=85), &library, 0),
            Choice::Spread(70)
        );
        assert_eq!(choose(&[], &only, &library, 0), Choice::Spread(70));
        let two = [photo(9), photo(70)];
        let ids = choose(&two, &photos(80..=85), &library, 0).ids();
        assert_eq!(
            ids[..4],
            [9, 70, 1, 2],
            "chosen first, no album beside a pin"
        );
        assert_eq!(ids.len(), MOST_PHOTOS);
        assert_eq!(ids.iter().filter(|id| **id == 9).count(), 1);
        let ids = choose(&[], &photos(80..=85), &library, 0).ids();
        assert_eq!(ids[..7], [80, 81, 82, 83, 84, 85, 1]);
        assert_eq!(choose(&[], &[], &[], 0), Choice::Each(vec![]));
    }

    #[test]
    fn shuffle_changes_the_library_photos_only_and_casts_come_last() {
        let mut library = photos(1..=20);
        library[0].clean = false;
        let first = choose(&[], &[], &library, 0).ids();
        let second = choose(&[], &[], &library, 1).ids();
        assert_ne!(first, second);
        assert_ne!(second, choose(&[], &[], &library, 2).ids());
        assert_eq!((first[19], second[19]), (1, 1));
        let pinned = photos(30..=32);
        assert_eq!(choose(&pinned, &[], &library, 5).ids()[..3], [30, 31, 32]);
    }
}
