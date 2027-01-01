//! The Honeycomb style: where its hexagons are on a screen of any size, and
//! how a photo is cut to one. They cover the screen and run off its edges.
//! The shape itself, its border and its roundness are the gallery's.

use super::Pixels;

/// Between two rows, as a part of the distance between two in a row.
const ROW: f64 = 0.866_025_403_784_438_6;
/// A hexagon's height in the same measure.
const HEIGHT: f64 = 1.154_700_538_379_251_5;
/// Less of a hexagon on screen than this, and nobody sees its photo change.
const SEEN: f64 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Comb {
    rows: usize,
    /// In the even rows; the odd rows have one more.
    columns: usize,
    pitch: f64,
    screen: (f64, f64),
}

impl Comb {
    /// The comb of about `tiles` hexagons that covers the screen.
    pub(super) fn fit(width: f64, height: f64, tiles: usize) -> Self {
        let (width, height) = (width.max(1.0), height.max(1.0));
        let comb = |rows: usize| {
            // The straight sides of the first and last row end on the screen's
            // edges, so no notch shows there.
            let pitch = height / ((rows - 1) as f64 * ROW + HEIGHT / 2.0);
            // An even row is centred; the odd ones reach half a hexagon more.
            let columns = (width / pitch).ceil().max(1.0) as usize;
            Self {
                rows,
                columns,
                pitch,
                screen: (width, height),
            }
        };
        // More rows are always more hexagons.
        let (mut low, mut high) = (1, 2);
        while comb(high).cells() < tiles && high < 1000 {
            (low, high) = (high, high * 2);
        }
        while high - low > 1 {
            let middle = (low + high) / 2;
            if comb(middle).cells() < tiles {
                low = middle;
            } else {
                high = middle;
            }
        }
        let (fewer, more) = (comb(low), comb(high));
        if tiles.abs_diff(fewer.cells()) <= tiles.abs_diff(more.cells()) {
            fewer
        } else {
            more
        }
    }

    pub(super) fn cells(&self) -> usize {
        self.rows * self.columns + self.rows / 2
    }

    /// Width and height of a hexagon's box, on whole pixels.
    pub(super) fn tile(&self) -> (i32, i32) {
        let pixels = |size: f64| size.round().max(1.0) as i32;
        (pixels(self.pitch), pixels(self.pitch * HEIGHT))
    }

    /// The top left corner of hexagon `cell`.
    pub(super) fn place(&self, cell: usize) -> Option<(f64, f64)> {
        if cell >= self.cells() {
            return None;
        }
        // Two rows, an even and an odd one, repeat.
        let pair = 2 * self.columns + 1;
        let (row, column) = match (cell / pair * 2, cell % pair) {
            (row, column) if column < self.columns => (row, column),
            (row, column) => (row + 1, column - self.columns),
        };
        let count = self.columns + row % 2;
        let left = (self.screen.0 - count as f64 * self.pitch) / 2.0;
        Some((
            (left + column as f64 * self.pitch).round(),
            (row as f64 * self.pitch * ROW - self.pitch * HEIGHT / 4.0).round(),
        ))
    }

    /// When each hexagon turns in a wave from the top right corner to the
    /// bottom left: 0 first, 1 last. The other two corners turn halfway.
    pub(super) fn wave(&self) -> Vec<f64> {
        let (width, height) = self.screen;
        (0..self.cells())
            .filter_map(|cell| self.place(cell))
            .map(|(x, y)| {
                let across = (x + self.pitch / 2.0) / width;
                let down = (y + self.pitch * HEIGHT / 2.0) / height;
                (1.0 - across.clamp(0.0, 1.0) + down.clamp(0.0, 1.0)) / 2.0
            })
            .collect()
    }

    /// Whether enough of hexagon `cell` is on screen to change its photo.
    pub(super) fn seen(&self, cell: usize) -> bool {
        let Some((x, _)) = self.place(cell) else {
            return false;
        };
        let shown = (x + self.pitch).min(self.screen.0) - x.max(0.0);
        // One hexagon can be far wider than an upright screen.
        shown >= (self.pitch * SEEN).min(self.screen.0)
    }
}

/// How photos are cut, in the worker that decodes them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cut {
    /// Logical pixels, and the screen's whole scale.
    pub tile: (i32, i32),
    pub scale: i32,
    /// From Settings: the gallery's Honeycomb border and roundness.
    pub border: u32,
    pub roundness: u32,
}

impl Cut {
    /// Large enough for a hexagon out of any usual photo.
    pub(super) fn decode_size(&self) -> (u32, u32) {
        let edge = (self.tile.1 * self.scale).clamp(64, 2160) as u32 * 2;
        (edge, edge)
    }

    /// The hexagon out of the middle of a photo, at the size it is shown.
    pub(super) fn cut(&self, photo: Pixels) -> Option<Pixels> {
        let (width, height) = (photo.width as u32, photo.height as u32);
        let photo = image::RgbaImage::from_raw(width, height, photo.data)?;
        let hexagon = crate::grid::cut_hexagon(
            &photo,
            (self.tile.0 as u32, self.tile.1 as u32),
            self.scale.max(1) as u32,
            self.border,
            self.roundness,
        )?;
        Some(super::texture_pixels(hexagon))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [(f64, f64); 5] = [
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3440.0, 1440.0),
        (1280.0, 800.0),
        (1080.0, 1920.0),
    ];

    #[test]
    fn the_comb_has_about_the_tiles_one_asks_for() {
        for (width, height) in SCREENS {
            for tiles in [12, 24, 60, 400] {
                let cells = Comb::fit(width, height, tiles).cells();
                let ratio = cells as f64 / tiles as f64;
                assert!((0.6..1.5).contains(&ratio), "{width}: {tiles} gave {cells}");
            }
            assert!(Comb::fit(width, height, 1).cells() >= 1);
        }
    }

    /// Every spot of the screen is nearer to the middle of some hexagon than
    /// that hexagon's own corners are, and inside its sides.
    #[test]
    fn hexagons_cover_the_screen_to_its_edges() {
        for (width, height) in SCREENS {
            let comb = Comb::fit(width, height, 24);
            let (w, h) = comb.tile();
            let (w, h) = (f64::from(w) + 2.0, f64::from(h) + 2.0);
            let places: Vec<_> = (0..comb.cells()).filter_map(|i| comb.place(i)).collect();
            assert_eq!(places.len(), comb.cells());
            for step in 0..400 {
                let (x, y) = (
                    f64::from(step % 20) / 19.0 * width,
                    f64::from(step / 20) / 19.0 * height,
                );
                let covered = places.iter().any(|(left, top)| {
                    let (dx, dy) = (
                        (x - left + 1.0 - w / 2.0).abs(),
                        (y - top + 1.0 - h / 2.0).abs(),
                    );
                    dx <= w / 2.0 && dy / h + dx / w * 0.5 <= 0.5
                });
                assert!(covered, "{width}x{height}: nothing at {x}, {y}");
            }
        }
    }

    #[test]
    fn slivers_at_the_sides_keep_their_photo() {
        for (width, height) in SCREENS {
            let comb = Comb::fit(width, height, 24);
            let seen = (0..comb.cells()).filter(|cell| comb.seen(*cell)).count();
            assert!(seen * 2 > comb.cells(), "{width}: {seen}");
            assert!(!comb.seen(comb.cells()));
        }
    }

    #[test]
    fn there_is_always_a_hexagon_to_change() {
        for (width, height) in SCREENS
            .into_iter()
            .chain([(1080.0, 1920.0), (1080.0, 2560.0)])
        {
            for tiles in 1..=40 {
                let comb = Comb::fit(width, height, tiles);
                let seen = (0..comb.cells()).any(|cell| comb.seen(cell));
                assert!(seen, "{width}x{height}, {tiles} tiles");
            }
        }
    }

    #[test]
    fn a_wave_runs_from_the_top_right_to_the_bottom_left() {
        for (width, height) in SCREENS {
            let comb = Comb::fit(width, height, 24);
            let wave = comb.wave();
            assert_eq!(wave.len(), comb.cells());
            // The turn of the hexagon nearest to a spot on the screen.
            let at = |x: f64, y: f64| {
                let away = |cell: &usize| {
                    let (left, top) = comb.place(*cell).unwrap();
                    let (w, h) = comb.tile();
                    (left + f64::from(w) / 2.0 - x).hypot(top + f64::from(h) / 2.0 - y)
                };
                let nearest = (0..wave.len()).min_by(|a, b| away(a).total_cmp(&away(b)));
                wave[nearest.unwrap()]
            };
            let (first, last) = (at(width, 0.0), at(0.0, height));
            assert!(first < 0.25 && last > 0.75, "{width}: {first} to {last}");
            for corner in [at(0.0, 0.0), at(width, height)] {
                assert!((0.3..0.7).contains(&corner), "{width}: {corner}");
            }
            assert!(wave.iter().all(|turn| (0.0..=1.0).contains(turn)));
        }
    }

    #[test]
    fn a_photo_becomes_a_hexagon_at_the_size_it_is_shown() {
        let cut = Cut {
            tile: (87, 100),
            scale: 2,
            border: 4,
            roundness: 18,
        };
        let photo = Pixels {
            width: 300,
            height: 200,
            data: [10, 200, 30, 255].repeat(300 * 200),
        };
        let hexagon = cut.cut(photo).unwrap();
        assert_eq!((hexagon.width, hexagon.height), (174, 200));
        let pixel = |x: usize, y: usize| &hexagon.data[(y * 174 + x) * 4..][..4];
        assert_eq!(pixel(87, 100), [10, 200, 30, 255]);
        assert_eq!(pixel(2, 2)[3], 0);
        // The border is left out of the photo: 2 of its 4 pixels, twice.
        assert_eq!(pixel(1, 100)[3], 0);
        assert_eq!(pixel(8, 100)[3], 255);
    }
}
