//! Surface layout: where the photos of the sectioned surface are.
//!
//! Grid works places out from its sections, columns and line height; the
//! walls look them up in a calculated [`PhotoWallLayout`]. The surface asks
//! the same questions of both through [`SurfaceLayout`], which is plain data.

use std::ops::Range;

use super::photo_wall_layout::{PhotoWallLayout, PhotoWallSectionBounds};
use super::GroupRange;

pub(super) enum SurfaceLayout<'a> {
    Grid(GridLayout<'a>),
    Wall(&'a PhotoWallLayout),
}

pub(super) struct GridLayout<'a> {
    pub ranges: &'a [GroupRange],
    pub sections: &'a [PhotoWallSectionBounds],
    pub columns: u32,
    pub line_height: f64,
}

/// One photo's place, in content coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub section: usize,
    pub y: f64,
    /// The photo's own height in a wall; the line with its captions in Grid.
    pub height: f64,
    /// What Up and Down keep to: the column in Grid, x in a wall.
    pub column: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VisiblePhoto {
    pub index: usize,
    pub section: usize,
    /// Row and column in the section; 0 in a wall, which has its own places.
    pub row: usize,
    pub column: usize,
}

impl SurfaceLayout<'_> {
    pub(super) fn place(&self, index: usize) -> Option<Place> {
        match self {
            Self::Grid(grid) => grid.place(index),
            Self::Wall(wall) => wall.item(index).map(|item| Place {
                section: item.section,
                y: item.y,
                height: item.height,
                column: item.x.round() as u32,
            }),
        }
    }

    /// The first photo of the line at `y`. Past the end, a wall answers with
    /// its last line and Grid with nothing.
    pub(super) fn photo_at(&self, y: f64) -> Option<usize> {
        match self {
            Self::Grid(grid) => grid.line_at(y).map(|(photos, _)| photos.start),
            Self::Wall(wall) => wall.photo_at(y),
        }
    }

    /// The photos with any part between `top` and `bottom`.
    pub(super) fn visible(&self, top: f64, bottom: f64) -> Vec<VisiblePhoto> {
        match self {
            Self::Grid(grid) => grid.visible(top, bottom),
            Self::Wall(wall) => wall
                .visible_row_indices(top, bottom)
                .into_iter()
                .flat_map(|row| &wall.items[wall.rows[row].item_range.clone()])
                .map(|item| VisiblePhoto {
                    index: item.photo_index,
                    section: item.section,
                    row: 0,
                    column: 0,
                })
                .collect(),
        }
    }

    /// The photo one line up (`direction` < 0) or down. `column` is Grid's
    /// preferred column, kept while crossing short lines.
    pub(super) fn vertical_neighbor(
        &self,
        index: usize,
        column: u32,
        direction: i32,
    ) -> Option<usize> {
        match self {
            Self::Grid(grid) => vertical_navigation_target(
                grid.ranges,
                index as u32,
                grid.columns,
                column,
                direction,
            )
            .map(|index| index as usize),
            Self::Wall(wall) => wall.vertical_neighbor(index, direction),
        }
    }

    /// The photo one viewport of `page` height up or down from `index`;
    /// the first or last of `count` photos where the content ends sooner.
    pub(super) fn page_target(
        &self,
        index: usize,
        direction: i32,
        page: f64,
        count: usize,
    ) -> Option<usize> {
        let y = self.place(index)?.y;
        let target = (y + f64::from(direction) * page).max(0.0);
        let last = count.checked_sub(1)?;
        match self {
            Self::Wall(wall) if wall.is_masonry() => wall
                .masonry_page_target(index, direction, target)
                .or(Some(if direction < 0 { 0 } else { last })),
            _ => self
                .photo_at(target)
                .or_else(|| (direction > 0).then_some(last)),
        }
    }
}

impl GridLayout<'_> {
    /// Stack the sections: each a heading and its lines of photos. Returns
    /// their places and the height of all.
    pub(super) fn stack(
        ranges: &[GroupRange],
        columns: u32,
        line_height: f64,
        header_height: impl Fn(usize) -> f64,
    ) -> (Vec<PhotoWallSectionBounds>, f64) {
        let mut y = 0.0;
        let sections = ranges
            .iter()
            .enumerate()
            .map(|(section, range)| {
                let lines = range
                    .end
                    .saturating_sub(range.start)
                    .div_ceil(columns.max(1) as usize);
                let header_y = y;
                let first_photo_y = header_y + header_height(section);
                y = first_photo_y + lines as f64 * line_height;
                PhotoWallSectionBounds {
                    header_y,
                    first_photo_y,
                    end_y: y,
                }
            })
            .collect();
        (sections, y)
    }

    fn columns(&self) -> usize {
        self.columns.max(1) as usize
    }

    fn place(&self, index: usize) -> Option<Place> {
        let section = section_index_for_photo(self.ranges, index)?;
        let local = index - self.ranges[section].start;
        let bounds = self.sections.get(section)?;
        Some(Place {
            section,
            y: bounds.first_photo_y + (local / self.columns()) as f64 * self.line_height,
            height: self.line_height,
            column: (local % self.columns()) as u32,
        })
    }

    /// The photos of the line at `y`, and that line's top. A heading counts
    /// as the first line below it.
    pub(super) fn line_at(&self, y: f64) -> Option<(Range<usize>, f64)> {
        let from = self.sections.partition_point(|bounds| bounds.end_y <= y);
        let (range, bounds) = self
            .ranges
            .iter()
            .zip(self.sections)
            .skip(from)
            .find(|(range, _)| range.start < range.end)?;
        let row = ((y - bounds.first_photo_y) / self.line_height)
            .floor()
            .max(0.0) as usize;
        let start = (range.start + row * self.columns()).min(range.end - 1);
        Some((
            start..(start + self.columns()).min(range.end),
            bounds.first_photo_y + row as f64 * self.line_height,
        ))
    }

    fn visible(&self, top: f64, bottom: f64) -> Vec<VisiblePhoto> {
        let columns = self.columns();
        let mut photos = Vec::new();
        for section in visible_section_span(self.sections, top, bottom) {
            let Some(range) = self.ranges.get(section) else {
                break;
            };
            let count = range.end.saturating_sub(range.start);
            let line = |y: f64| (y - self.sections[section].first_photo_y) / self.line_height;
            let first = line(top).floor().max(0.0) as usize;
            let end = (line(bottom).ceil().max(0.0) as usize).min(count.div_ceil(columns));
            for row in first..end {
                for column in 0..columns.min(count - row * columns) {
                    photos.push(VisiblePhoto {
                        index: range.start + row * columns + column,
                        section,
                        row,
                        column,
                    });
                }
            }
        }
        photos
    }

    /// Within one line of the top, the first photo: its line keeps its place
    /// when the tile size changes, so the scroll position can too. The middle
    /// of the viewport would ask for a position above the content.
    pub(super) fn upper_edge_photo(&self, scroll_y: f64, lower: f64) -> Option<(usize, f64)> {
        if scroll_y - lower > self.line_height {
            return None;
        }
        self.ranges
            .iter()
            .zip(self.sections)
            .find(|(range, _)| range.start < range.end)
            .map(|(range, bounds)| (range.start, bounds.first_photo_y - scroll_y))
    }
}

/// The sections, headings included, that touch `top..=bottom`. They are
/// ordered by Y, so a large catalog is not scanned on every scroll.
pub(super) fn visible_section_span(
    geometry: &[PhotoWallSectionBounds],
    top: f64,
    bottom: f64,
) -> Range<usize> {
    let start = geometry.partition_point(|section| section.end_y < top);
    let end = geometry.partition_point(|section| section.header_y <= bottom);
    start.min(end)..end
}

pub(super) fn section_index_for_photo(ranges: &[GroupRange], photo_index: usize) -> Option<usize> {
    let index = ranges.partition_point(|range| range.end <= photo_index);
    ranges
        .get(index)
        .filter(|range| photo_index >= range.start && photo_index < range.end)
        .map(|_| index)
}

pub(super) fn vertical_navigation_target(
    ranges: &[GroupRange],
    current: u32,
    columns: u32,
    preferred_column: u32,
    direction: i32,
) -> Option<u32> {
    let columns = columns.max(1) as usize;
    let section = section_index_for_photo(ranges, current as usize)?;
    let current_range = ranges.get(section)?;
    let local = current as usize - current_range.start;
    let row = local / columns;

    let pick_row = |range: &GroupRange, row: usize| -> Option<u32> {
        let count = range.end.saturating_sub(range.start);
        if count == 0 {
            return None;
        }
        let row_start = row.saturating_mul(columns);
        if row_start >= count {
            return None;
        }
        let row_len = (count - row_start).min(columns);
        let column = (preferred_column as usize).min(row_len.saturating_sub(1));
        Some((range.start + row_start + column) as u32)
    };

    if direction < 0 {
        if row > 0 {
            return pick_row(current_range, row - 1);
        }
        for range in ranges[..section].iter().rev() {
            let count = range.end.saturating_sub(range.start);
            if count == 0 {
                continue;
            }
            return pick_row(range, (count - 1) / columns);
        }
    } else if direction > 0 {
        let count = current_range.end.saturating_sub(current_range.start);
        let last_row = count.saturating_sub(1) / columns;
        if row < last_row {
            return pick_row(current_range, row + 1);
        }
        for range in ranges.iter().skip(section + 1) {
            if range.start < range.end {
                return pick_row(range, 0);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(ends: &[usize]) -> Vec<GroupRange> {
        let mut start = 0;
        ends.iter()
            .map(|&end| GroupRange {
                start: std::mem::replace(&mut start, end),
                end,
                label: String::new(),
                folder_id: end as i64,
            })
            .collect()
    }

    /// Three folders of 5, 0 and 7 photos in 3 columns, lines of 100 under
    /// headings of 70: lines at 70 and 170, an empty folder at 270, then
    /// lines at 410, 510 and 610, ending at 710.
    fn with_grid(check: impl FnOnce(SurfaceLayout<'_>)) {
        let ranges = ranges(&[5, 5, 12]);
        let (sections, height) = GridLayout::stack(&ranges, 3, 100.0, |_| 70.0);
        assert_eq!(height, 710.0);
        check(SurfaceLayout::Grid(GridLayout {
            ranges: &ranges,
            sections: &sections,
            columns: 3,
            line_height: 100.0,
        }));
    }

    #[test]
    fn grid_places_photos_in_lines_under_their_heading() {
        with_grid(|grid| {
            for (index, expected) in [
                (0, Some((0, 70.0, 0))),
                (4, Some((0, 170.0, 1))),
                (5, Some((2, 410.0, 0))),
                (11, Some((2, 610.0, 0))),
                (12, None),
            ] {
                let place = grid.place(index).map(|p| (p.section, p.y, p.column));
                assert_eq!(place, expected, "photo {index}");
            }
        });
    }

    #[test]
    fn grid_finds_the_line_at_a_height() {
        with_grid(|grid| {
            for (y, expected) in [
                (0.0, Some(0)),
                (169.0, Some(0)),
                (170.0, Some(3)),
                // An empty folder's heading belongs to the next photos.
                (300.0, Some(5)),
                (615.0, Some(11)),
                (710.0, None),
            ] {
                assert_eq!(grid.photo_at(y), expected, "at {y}");
            }
        });
    }

    #[test]
    fn grid_lists_exactly_the_photos_in_view() {
        with_grid(|grid| {
            for (top, bottom, expected) in [
                (0.0, 100.0, 0..3),
                (150.0, 200.0, 0..5),
                (200.0, 420.0, 3..8),
                (280.0, 400.0, 0..0),
                (600.0, 2000.0, 8..12),
            ] {
                let indexes: Vec<_> = grid.visible(top, bottom).iter().map(|p| p.index).collect();
                assert_eq!(indexes, expected.collect::<Vec<_>>(), "{top}..{bottom}");
            }
        });
    }

    #[test]
    fn grid_pages_by_height_and_stops_at_either_end() {
        with_grid(|grid| {
            for (index, direction, expected) in
                [(0, 1, 3), (3, 1, 5), (11, 1, 11), (11, -1, 5), (4, -1, 0)]
            {
                assert_eq!(
                    grid.page_target(index, direction, 150.0, 12),
                    Some(expected),
                    "photo {index}, direction {direction}"
                );
            }
        });
    }

    #[test]
    fn near_the_top_the_first_photo_holds_the_scroll_position() {
        with_grid(|grid| {
            let SurfaceLayout::Grid(grid) = grid else {
                unreachable!()
            };
            assert_eq!(grid.upper_edge_photo(20.0, 0.0), Some((0, 50.0)));
            assert_eq!(grid.upper_edge_photo(101.0, 0.0), None);
        });
    }

    #[test]
    fn binary_visible_section_span_keeps_exact_boundary_semantics() {
        let geometry = [
            PhotoWallSectionBounds {
                header_y: 0.0,
                first_photo_y: 70.0,
                end_y: 370.0,
            },
            PhotoWallSectionBounds {
                header_y: 370.0,
                first_photo_y: 440.0,
                end_y: 740.0,
            },
            PhotoWallSectionBounds {
                header_y: 740.0,
                first_photo_y: 810.0,
                end_y: 1110.0,
            },
        ];
        assert_eq!(visible_section_span(&geometry, 370.0, 740.0), 0..3);
        assert_eq!(visible_section_span(&geometry, 371.0, 739.0), 1..2);
        assert_eq!(visible_section_span(&geometry, 1200.0, 1300.0), 3..3);
    }
}
