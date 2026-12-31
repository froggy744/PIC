use std::ops::Range;

pub(super) const WALL_GAP: f64 = 0.0;
pub(super) const WALL_SIDE_MARGIN: f64 = 0.0;

#[derive(Clone, Debug)]
pub(super) struct PhotoWallSection {
    pub photo_range: Range<usize>,
    pub header_height: f64,
}

#[derive(Clone, Debug)]
pub(super) struct PhotoWallItem {
    pub photo_index: usize,
    pub section: usize,
    pub row: usize,
    // Shared gallery APIs use f64; all wall allocations are whole pixels.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
pub(super) struct PhotoWallRow {
    pub item_range: Range<usize>,
    pub y: f64,
    pub image_height: f64,
    pub block_height: f64,
    ideal_height: f64,
    ideal_block_height: f64,
    justified: bool,
}

#[derive(Clone, Debug)]
pub(super) struct PhotoWallSectionBounds {
    pub header_y: f64,
    pub first_photo_y: f64,
    pub end_y: f64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct PhotoWallLayout {
    pub items: Vec<PhotoWallItem>,
    pub rows: Vec<PhotoWallRow>,
    pub sections: Vec<PhotoWallSectionBounds>,
    pub total_height: f64,
    lookup: Vec<Option<usize>>,
    aspect_ratios: Vec<f64>,
    viewport_width: f64,
    masonry_columns: Vec<Vec<usize>>,
    masonry_column_x: Vec<f64>,
    masonry_row_bottoms: Vec<f64>,
}

fn ratio(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

// The first column supplies a stable logical point across successive widths.
// Picking the first globally sorted overlapping tile can switch columns as
// rounded edges move, accumulating viewport drift even on a round trip.
enum MasonryAnchor {
    Header {
        section: usize,
        offset: f64,
    },
    Photo {
        photo: usize,
        fraction: f64,
    },
    Gap {
        photo: usize,
        offset: f64,
    },
    Tail {
        section: usize,
        photo: usize,
        fraction: f64,
    },
    End {
        offset: f64,
    },
}

// Allocate whole pixels by largest remainder, then accumulate those widths.
// The optional one-pixel minimum only applies when the row has enough pixels.
fn integer_widths(ratios: &[f64], available: i32) -> Vec<i32> {
    let sum: f64 = ratios.iter().sum();
    let ideal: Vec<_> = ratios
        .iter()
        .map(|r| f64::from(available) * r / sum)
        .collect();
    let minimum = i32::from(available as usize >= ratios.len());
    let mut widths: Vec<_> = ideal
        .iter()
        .map(|w| (w.floor() as i32).max(minimum))
        .collect();
    let mut remainder = available - widths.iter().sum::<i32>();
    let mut order: Vec<_> = (0..widths.len()).collect();
    order.sort_by(|&a, &b| {
        ideal[b]
            .fract()
            .total_cmp(&ideal[a].fract())
            .then(a.cmp(&b))
    });
    while remainder > 0 {
        for &i in &order {
            if remainder == 0 {
                break;
            }
            widths[i] += 1;
            remainder -= 1;
        }
    }
    while remainder < 0 {
        for &i in order.iter().rev() {
            if remainder == 0 {
                break;
            }
            if widths[i] > minimum {
                widths[i] -= 1;
                remainder += 1;
            }
        }
    }
    widths
}

impl PhotoWallLayout {
    pub fn calculate_masonry(
        ratios: &[f64],
        sections: &[PhotoWallSection],
        viewport: i32,
        preferred_width: i32,
    ) -> Self {
        let masonry = super::masonry_layout::MasonryLayout::calculate(
            ratios,
            sections,
            viewport,
            preferred_width,
        );
        let mut layout = Self {
            items: masonry.items,
            sections: masonry.sections,
            total_height: masonry.total_height,
            lookup: vec![None; ratios.len()],
            aspect_ratios: ratios.iter().copied().map(ratio).collect(),
            viewport_width: viewport.max(1) as f64,
            masonry_columns: vec![Vec::new(); masonry.column_count],
            masonry_column_x: masonry.column_x,
            ..Self::default()
        };
        layout.index_masonry_items();
        layout
    }

    fn index_masonry_items(&mut self) {
        self.rows.clear();
        self.lookup.fill(None);
        self.masonry_row_bottoms.clear();
        for column in &mut self.masonry_columns {
            column.clear();
        }
        self.items
            .sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut max_bottom = 0.0_f64;
        for (index, item) in self.items.iter_mut().enumerate() {
            item.row = index;
            self.lookup[item.photo_index] = Some(index);
            let column = self
                .masonry_column_x
                .partition_point(|&x| x <= item.x)
                .saturating_sub(1);
            self.masonry_columns[column].push(index);
            max_bottom = max_bottom.max(item.y + item.height);
            self.masonry_row_bottoms.push(max_bottom);
            self.rows.push(PhotoWallRow {
                item_range: index..index + 1,
                y: item.y,
                image_height: item.height,
                block_height: item.height,
                ideal_height: item.height,
                ideal_block_height: item.height,
                justified: false,
            });
        }
    }

    /// Resize existing columns without rerunning shortest-column placement.
    /// Gaps stay fixed; common ideal widths and cumulative shared edges keep
    /// every column on the same scale. Return the mapped logical viewport top.
    pub fn resize_masonry(&mut self, viewport: i32, anchor_y: f64) -> Option<f64> {
        let gap = super::masonry_layout::MASONRY_GAP;
        let viewport = viewport.max(1) as usize;
        let side = gap.min((viewport - 1) / 2);
        let content = viewport - 2 * side;
        let columns = self.masonry_columns.len();
        if columns == 0 || content < columns + (columns - 1) * gap {
            return None;
        }
        let available = content - (columns - 1) * gap;
        let ideal_width = available as f64 / columns as f64;
        let widths: Vec<_> = (0..columns)
            .map(|column| available / columns + usize::from(column < available % columns))
            .collect();
        let mut x = side as f64;
        let positions: Vec<_> = widths
            .iter()
            .map(|&width| {
                let left = x;
                x += (width + gap) as f64;
                left
            })
            .collect();
        let section = self
            .sections
            .partition_point(|bounds| bounds.end_y <= anchor_y);
        let anchor = if let Some(bounds) = self.sections.get(section) {
            if anchor_y < bounds.first_photo_y {
                MasonryAnchor::Header {
                    section,
                    offset: anchor_y - bounds.header_y,
                }
            } else {
                let reference = &self.masonry_columns[0];
                let position = reference.partition_point(|&row| self.items[row].y <= anchor_y);
                let item = position
                    .checked_sub(1)
                    .and_then(|p| reference.get(p))
                    .map(|&row| &self.items[row]);
                match item.filter(|item| item.section == section) {
                    Some(item) if anchor_y < item.y + item.height => MasonryAnchor::Photo {
                        photo: item.photo_index,
                        fraction: (anchor_y - item.y) / item.height,
                    },
                    Some(item)
                        if anchor_y <= item.y + item.height + gap as f64
                            && reference
                                .get(position)
                                .is_some_and(|&row| self.items[row].section == section) =>
                    {
                        MasonryAnchor::Gap {
                            photo: item.photo_index,
                            offset: anchor_y - item.y - item.height,
                        }
                    }
                    Some(item) => MasonryAnchor::Tail {
                        section,
                        photo: item.photo_index,
                        fraction: (anchor_y - item.y - item.height)
                            / (bounds.end_y - item.y - item.height),
                    },
                    None => MasonryAnchor::Header {
                        section,
                        offset: anchor_y - bounds.header_y,
                    },
                }
            }
        } else {
            MasonryAnchor::End {
                offset: anchor_y - self.total_height,
            }
        };
        let old_positions = &self.masonry_column_x;
        let mut cursor = 0.0_f64;
        let mut item_index = 0;
        for (section, bounds) in self.sections.iter_mut().enumerate() {
            let header = bounds.first_photo_y - bounds.header_y;
            bounds.header_y = cursor.round();
            cursor += header;
            bounds.first_photo_y = cursor.round();
            let mut bottoms = vec![cursor; columns];
            let mut tops = vec![bounds.first_photo_y; columns];
            let section_start = item_index;
            while item_index < self.items.len() && self.items[item_index].section == section {
                let item = &mut self.items[item_index];
                item_index += 1;
                let column = old_positions
                    .partition_point(|&x| x <= item.x)
                    .saturating_sub(1);
                item.x = positions[column];
                item.y = tops[column];
                item.width = widths[column] as f64;
                let ratio = super::masonry_layout::masonry_aspect_ratio(
                    self.aspect_ratios[item.photo_index],
                );
                let ideal_height = (ideal_width / ratio).max(1.0);
                item.height = (bottoms[column] + ideal_height).round() - item.y;
                tops[column] = item.y + item.height + gap as f64;
                bottoms[column] += ideal_height + gap as f64;
            }
            cursor = bottoms.into_iter().fold(cursor, f64::max);
            if item_index > section_start {
                cursor -= gap as f64;
            }
            bounds.end_y = cursor.round();
        }
        self.total_height = cursor.round().max(1.0);
        self.viewport_width = viewport as f64;
        self.masonry_column_x = positions;
        self.index_masonry_items();
        Some(match anchor {
            MasonryAnchor::Header { section, offset } => self.sections[section].header_y + offset,
            MasonryAnchor::Photo { photo, fraction } => {
                let item = self.item(photo).unwrap();
                item.y + item.height * fraction
            }
            MasonryAnchor::Gap { photo, offset } => {
                let item = self.item(photo).unwrap();
                item.y + item.height + offset
            }
            MasonryAnchor::Tail {
                section,
                photo,
                fraction,
            } => {
                let item = self.item(photo).unwrap();
                let bottom = item.y + item.height;
                bottom + (self.sections[section].end_y - bottom) * fraction
            }
            MasonryAnchor::End { offset } => self.total_height + offset,
        })
    }

    // Column entries have monotonically increasing tops and bottoms. Binary
    // search each column so scrolling only visits the viewport plus overscan.
    pub fn calculate_honeycomb(
        count: usize,
        sections: &[PhotoWallSection],
        viewport: i32,
        target: i32,
        gap: f64,
    ) -> Self {
        let mut layout = Self {
            lookup: vec![None; count],
            viewport_width: viewport as f64,
            ..Self::default()
        };
        let (columns, w, h, dx, dy) =
            super::honeycomb::metrics(viewport as f64, target as f64, gap);
        let mut y = 0.0;
        for (section, spec) in sections.iter().enumerate() {
            let header_y = y;
            y += spec.header_height;
            let first_photo_y = y;
            let mut start = spec.photo_range.start;
            let mut local_row = 0;
            while start < spec.photo_range.end {
                let edge_row = local_row % 2 == 0;
                let row_columns = columns + usize::from(edge_row);
                let end = (start + row_columns).min(spec.photo_range.end);
                let row = layout.rows.len();
                let first = layout.items.len();
                let shift = if edge_row { -w / 2.0 } else { (dx - w) / 2.0 };
                for (column, photo_index) in (start..end).enumerate() {
                    layout.lookup[photo_index] = Some(layout.items.len());
                    layout.items.push(PhotoWallItem {
                        photo_index,
                        section,
                        row,
                        x: shift + column as f64 * dx,
                        y,
                        width: w,
                        height: h,
                    });
                }
                layout.rows.push(PhotoWallRow {
                    item_range: first..layout.items.len(),
                    y,
                    image_height: h,
                    block_height: h,
                    ideal_height: h,
                    ideal_block_height: h,
                    justified: false,
                });
                y += dy;
                local_row += 1;
                start = end;
            }
            if local_row > 0 {
                y += h - dy + gap;
            }
            layout.sections.push(PhotoWallSectionBounds {
                header_y,
                first_photo_y,
                end_y: y,
            });
        }
        layout.total_height = y;
        layout
    }

    pub fn visible_row_indices(&self, top: f64, bottom: f64) -> Vec<usize> {
        if self.masonry_columns.is_empty() {
            return self.visible_rows(top, bottom).collect();
        }
        if bottom <= top {
            return Vec::new();
        }
        let mut visible = Vec::new();
        for column in &self.masonry_columns {
            let start = column
                .partition_point(|&row| self.rows[row].y + self.rows[row].block_height <= top);
            visible.extend(
                column[start..]
                    .iter()
                    .copied()
                    .take_while(|&row| self.rows[row].y < bottom),
            );
        }
        visible.sort_unstable();
        visible
    }

    pub fn is_masonry(&self) -> bool {
        !self.masonry_columns.is_empty()
    }

    /// The first photo of the line at `y`; past the end, of the last line.
    pub fn photo_at(&self, y: f64) -> Option<usize> {
        if self.is_masonry() {
            return self
                .visible_row_indices(y, y + 1.0)
                .first()
                .map(|&row| &self.items[row])
                .or_else(|| self.items.last())
                .map(|item| item.photo_index);
        }
        let row = self
            .rows
            .partition_point(|row| row.y + row.block_height <= y);
        let row = self.rows.get(row).or_else(|| self.rows.last())?;
        Some(self.items.get(row.item_range.start)?.photo_index)
    }

    /// The photo above or below on screen.
    pub fn vertical_neighbor(&self, photo_index: usize, direction: i32) -> Option<usize> {
        if self.is_masonry() {
            return self.masonry_vertical_neighbor(photo_index, direction);
        }
        let item = self.item(photo_index)?;
        let row = if direction < 0 {
            item.row.checked_sub(1)?
        } else {
            item.row + 1
        };
        let middle = |item: &PhotoWallItem| item.x + item.width * 0.5;
        let row = self.rows.get(row)?;
        self.items[row.item_range.clone()]
            .iter()
            .min_by(|a, b| {
                (middle(a) - middle(item))
                    .abs()
                    .total_cmp(&(middle(b) - middle(item)).abs())
            })
            .map(|item| item.photo_index)
    }

    /// Masonry's columns run out of step, so a page goes to the photo nearest
    /// `target_y` among those further on (or back) in order.
    pub fn masonry_page_target(
        &self,
        photo_index: usize,
        direction: i32,
        target_y: f64,
    ) -> Option<usize> {
        let current_y = self.item(photo_index)?.y;
        self.items
            .iter()
            .filter(|item| {
                if direction < 0 {
                    item.photo_index < photo_index && item.y <= current_y
                } else {
                    item.photo_index > photo_index && item.y >= current_y
                }
            })
            .min_by(|left, right| {
                (left.y - target_y)
                    .abs()
                    .total_cmp(&(right.y - target_y).abs())
            })
            .map(|item| item.photo_index)
    }

    fn masonry_vertical_neighbor(&self, photo_index: usize, direction: i32) -> Option<usize> {
        let item = self.item(photo_index)?;
        let column_index = self
            .masonry_column_x
            .partition_point(|&x| x <= item.x)
            .saturating_sub(1);
        let column = self.masonry_columns.get(column_index)?;
        let position = column.binary_search(&item.row).ok()?;
        let next = if direction < 0 {
            position.checked_sub(1)?
        } else {
            position + 1
        };
        Some(self.items[*column.get(next)?].photo_index)
    }

    /// The tile beside `photo_index` on screen. Masonry fills the shortest
    /// column, so the next photo in order can sit in any column; Left/Right
    /// follow the picture instead: the tile in the adjacent column whose
    /// middle is nearest. Past the last column Right wraps to the first
    /// column's next tile below, and Left mirrors it, like reading lines.
    pub fn masonry_horizontal_neighbor(&self, photo_index: usize, direction: i32) -> Option<usize> {
        let item = self.item(photo_index)?;
        let columns = self.masonry_columns.len();
        let column_index = self
            .masonry_column_x
            .partition_point(|&x| x <= item.x)
            .saturating_sub(1);
        let middle = item.y + item.height * 0.5;
        let middle_of = |row: usize| self.items[row].y + self.items[row].height * 0.5;
        let adjacent = if direction < 0 {
            column_index.checked_sub(1)
        } else {
            Some(column_index + 1).filter(|&column| column < columns)
        };
        let row = match adjacent {
            Some(column) => self.masonry_columns[column]
                .iter()
                .copied()
                .min_by(|&a, &b| {
                    (middle_of(a) - middle)
                        .abs()
                        .total_cmp(&(middle_of(b) - middle).abs())
                })?,
            None if direction < 0 => self
                .masonry_columns
                .last()?
                .iter()
                .copied()
                .rev()
                .find(|&row| middle_of(row) < middle)?,
            None => self
                .masonry_columns
                .first()?
                .iter()
                .copied()
                .find(|&row| middle_of(row) > middle)?,
        };
        Some(self.items[row].photo_index)
    }

    pub fn calculate(
        aspect_ratios: &[f64],
        sections: &[PhotoWallSection],
        viewport_width: f64,
        target_height: f64,
        caption_height: f64,
    ) -> Self {
        let viewport = if viewport_width.is_finite() {
            viewport_width.round().max(1.0)
        } else {
            1.0
        };
        let margin = WALL_SIDE_MARGIN.min((viewport - 1.0) * 0.5);
        let usable = viewport - 2.0 * margin;
        let target = if target_height.is_finite() {
            target_height.max(1.0)
        } else {
            100.0
        };
        let caption = if caption_height.is_finite() {
            caption_height.round().max(0.0)
        } else {
            0.0
        };
        let mut layout = Self {
            lookup: vec![None; aspect_ratios.len()],
            aspect_ratios: aspect_ratios.iter().copied().map(ratio).collect(),
            viewport_width: viewport,
            ..Self::default()
        };
        let mut y = 0.0;
        let mut ideal_y = 0.0;
        for (section_index, section) in sections.iter().enumerate() {
            let header_y = y;
            let header = if section.header_height.is_finite() {
                section.header_height.round().max(0.0)
            } else {
                0.0
            };
            y += header;
            ideal_y += header;
            let first_photo_y = y;
            let mut start = section.photo_range.start.min(aspect_ratios.len());
            let section_end = section.photo_range.end.min(aspect_ratios.len());
            while start < section_end {
                let mut end = start;
                let mut sum = 0.0;
                // Stop on reaching the target width. A single wide image still
                // produces a row, and tiny viewports never gain negative space.
                while end < section_end && end - start < usable as usize {
                    // Leave positive image space before adding another gap.
                    if end > start && WALL_GAP * (end - start) as f64 >= usable {
                        break;
                    }
                    sum += ratio(aspect_ratios[end]);
                    end += 1;
                    if sum * target + WALL_GAP * (end - start - 1) as f64 >= usable {
                        break;
                    }
                }
                let crossed = sum * target + WALL_GAP * (end - start - 1) as f64 >= usable;
                let fitted = |sum: f64, count: usize| {
                    (usable - WALL_GAP * count.saturating_sub(1) as f64).max(f64::EPSILON) / sum
                };
                if crossed && end - start > 1 {
                    let before_sum = sum - ratio(aspect_ratios[end - 1]);
                    let before_h = fitted(before_sum, end - start - 1);
                    let after_h = fitted(sum, end - start);
                    let before_ok = (target * 0.65..=target * 1.20).contains(&before_h);
                    let after_ok = (target * 0.65..=target * 1.20).contains(&after_h);
                    if before_ok
                        && (!after_ok || (before_h - target).abs() < (after_h - target).abs())
                    {
                        end -= 1;
                        sum = before_sum;
                    }
                }
                // Sparse final rows stay at target height if justification
                // would exceed the existing preferred height band by 20%.
                let fitted_height = fitted(sum, end - start);
                let justified = crossed || fitted_height <= target * 1.20;
                let ideal_height = if justified { fitted_height } else { target };
                let height = (ideal_y + ideal_height.max(1.0)).round() - y;
                let available = if justified {
                    usable
                } else {
                    (ideal_height * sum)
                        .round()
                        .max((end - start) as f64)
                        .min(usable)
                } as i32;
                let widths = integer_widths(&layout.aspect_ratios[start..end], available);
                let row_index = layout.rows.len();
                let item_start = layout.items.len();
                let mut x = margin;
                for photo_index in start..end {
                    let width = f64::from(widths[photo_index - start]);
                    layout.lookup[photo_index] = Some(layout.items.len());
                    layout.items.push(PhotoWallItem {
                        photo_index,
                        section: section_index,
                        row: row_index,
                        x,
                        y,
                        width,
                        height,
                    });
                    x += width + WALL_GAP;
                }
                layout.rows.push(PhotoWallRow {
                    item_range: item_start..layout.items.len(),
                    y,
                    image_height: height,
                    block_height: height + caption,
                    ideal_height,
                    ideal_block_height: ideal_height + caption,
                    justified,
                });
                y += height + caption + WALL_GAP;
                ideal_y += ideal_height.max(1.0) + caption + WALL_GAP;
                start = end;
            }
            layout.sections.push(PhotoWallSectionBounds {
                header_y,
                first_photo_y,
                end_y: y,
            });
        }
        layout.total_height = y.max(1.0);
        layout.trace_rows();
        layout
    }

    /// Scale the photo area horizontally and vertically by `factor`, exactly
    /// like resizing a picture: no row is re-broken, no photo changes row, and
    /// widths are redistributed to whole pixels using the original aspect
    /// ratios. Section header bands keep their fixed height and are only shifted. `anchor_y` is a y in the old layout;
    /// the returned value is the same content point in the scaled layout.
    pub fn scale_photo_area(&mut self, factor: f64, anchor_y: f64) -> f64 {
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        let viewport = (self.viewport_width * factor).round().max(1.0);
        let old_total = self.total_height;
        let mut cursor = 0.0;
        let mut ideal_cursor = 0.0;
        let mut mapped = None;
        let mut row_index = 0;
        for (section_index, bounds) in self.sections.iter_mut().enumerate() {
            let old_header = bounds.header_y;
            let old_first = bounds.first_photo_y;
            let old_end = bounds.end_y;
            bounds.header_y = cursor;
            cursor += old_first - old_header;
            ideal_cursor += old_first - old_header;
            bounds.first_photo_y = cursor;
            if (old_header..old_first).contains(&anchor_y) {
                mapped = Some(bounds.header_y + anchor_y - old_header);
            }
            while row_index < self.rows.len()
                && self.items[self.rows[row_index].item_range.start].section == section_index
            {
                let row = &mut self.rows[row_index];
                row_index += 1;
                let old_y = row.y;
                let old_block = row.block_height;
                row.ideal_height *= factor;
                row.ideal_block_height *= factor;
                row.y = cursor;
                // Round shared vertical edges so row-height error cannot
                // accumulate through a long collection during resizing.
                let caption = (row.ideal_block_height - row.ideal_height).round().max(0.0);
                ideal_cursor += row.ideal_height.max(1.0);
                row.image_height = ideal_cursor.round() - cursor;
                row.block_height = row.image_height + caption;
                ideal_cursor += caption;
                if (old_y..old_y + old_block).contains(&anchor_y) {
                    mapped = Some(cursor + (anchor_y - old_y) / old_block * row.block_height);
                }
                let tiles = &mut self.items[row.item_range.clone()];
                let ratios: Vec<_> = tiles
                    .iter()
                    .map(|item| self.aspect_ratios[item.photo_index])
                    .collect();
                let available = if row.justified {
                    viewport
                } else {
                    (row.ideal_height * ratios.iter().sum::<f64>())
                        .round()
                        .min(viewport)
                } as i32;
                let widths = integer_widths(&ratios, available);
                let mut x = 0;
                for (item, width) in tiles.iter_mut().zip(widths) {
                    item.x = f64::from(x);
                    item.y = cursor;
                    item.width = f64::from(width);
                    item.height = row.image_height;
                    x += width;
                }
                cursor += row.block_height;
            }
            bounds.end_y = cursor;
            if anchor_y == old_end {
                mapped = Some(cursor);
            }
        }
        self.viewport_width = viewport;
        self.total_height = cursor.max(1.0);
        self.trace_rows();
        mapped.unwrap_or(cursor + (anchor_y - old_total))
    }

    fn trace_rows(&self) {
        if std::env::var_os("PICASA_TRACE").is_none() {
            return;
        }
        eprintln!(
            "PIC_WALL_LAYOUT viewport_width={} photos={} rows={} sections={} height={}",
            self.viewport_width,
            self.items.len(),
            self.rows.len(),
            self.sections.len(),
            self.total_height
        );
        if std::env::var_os("PICASA_TRACE_WALL_ROWS").is_none() {
            return;
        }
        for row in &self.rows {
            let tiles = &self.items[row.item_range.clone()];
            let row_width_sum: f64 = tiles.iter().map(|tile| tile.width).sum();
            eprintln!("PIC_WALL_ROW viewport_width={} row_width_sum={} remainder={} tile_count={} justified={}",
                self.viewport_width, row_width_sum, self.viewport_width - row_width_sum,
                tiles.len(), row.justified);
        }
    }

    pub fn visible_rows(&self, top: f64, bottom: f64) -> Range<usize> {
        let start = if self.masonry_columns.is_empty() {
            self.rows
                .partition_point(|row| row.y + row.block_height <= top)
        } else {
            self.masonry_row_bottoms.partition_point(|&end| end <= top)
        };
        if bottom <= top {
            return start..start;
        }
        let end = self.rows.partition_point(|row| row.y < bottom);
        start.min(end)..end
    }

    pub fn item(&self, photo_index: usize) -> Option<&PhotoWallItem> {
        self.lookup
            .get(photo_index)
            .copied()
            .flatten()
            .and_then(|index| self.items.get(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn layout(ratios: &[f64], width: f64, target: f64) -> PhotoWallLayout {
        PhotoWallLayout::calculate(
            ratios,
            &[PhotoWallSection {
                photo_range: 0..ratios.len(),
                header_height: 0.0,
            }],
            width,
            target,
            0.0,
        )
    }
    #[test]
    fn integer_rows_fill_exactly_after_repeated_resizes_and_zoom() {
        let ratios = [1.5, 0.7, 1.0, 1.8, 0.6, 1.2, 1.3, 0.8, 1.6, 1.1];
        for target in [32.0, 137.0, 240.0] {
            let mut wall = layout(&ratios, 799.0, target);
            let mut width = 799.0;
            for next in [799.0, 801.0, 997.0, 43.0, 1401.0, 799.0] {
                wall.scale_photo_area(next / width, 0.0);
                for row in &wall.rows {
                    let tiles = &wall.items[row.item_range.clone()];
                    let mut edge = 0.0;
                    for tile in tiles {
                        for value in [tile.x, tile.y, tile.width, tile.height] {
                            assert_eq!(value.fract(), 0.0, "fractional tile: {tile:?}");
                        }
                        assert_eq!(tile.x, edge);
                        edge += tile.width;
                    }
                    if row.item_range.end < wall.items.len() {
                        assert_eq!(edge, next);
                    }
                }
                width = next;
            }
        }
    }

    #[test]
    fn reasonable_final_row_is_justified() {
        let wall = layout(&[1.0; 7], 799.0, 100.0);
        assert_eq!(wall.rows.len(), 1);
        assert_eq!(wall.items.iter().map(|item| item.width).sum::<f64>(), 799.0);
        assert_eq!(wall.rows[0].image_height, 114.0);
    }

    #[test]
    fn completed_rows_fill_width() {
        let l = layout(&[1.5; 8], 800.0, 180.0);
        for row in &l.rows[..l.rows.len() - 1] {
            let last = &l.items[row.item_range.end - 1];
            assert!((last.x + last.width - 800.0).abs() < 0.001);
            for item in &l.items[row.item_range.clone()] {
                assert!((item.width - item.height * 1.5).abs() <= 1.0 + 1.5);
            }
        }
    }
    #[test]
    fn final_row_uses_target_height() {
        let l = layout(&[1.0, 1.0], 1000.0, 100.0);
        assert_eq!(l.rows.len(), 1);
        assert_eq!(l.items[0].x, 0.0);
        assert_eq!(l.items[0].height, 100.0);
        assert_eq!(l.items[1].x, 100.0);
    }
    #[test]
    fn rows_do_not_cross_sections() {
        let l = PhotoWallLayout::calculate(
            &[1.0; 6],
            &[
                PhotoWallSection {
                    photo_range: 0..2,
                    header_height: 70.0,
                },
                PhotoWallSection {
                    photo_range: 2..6,
                    header_height: 70.0,
                },
            ],
            800.0,
            100.0,
            24.0,
        );
        assert_eq!(l.items[0].y, 70.0);
        assert_eq!(l.items[2].y, 264.0);
        for row in &l.rows {
            let section = l.items[row.item_range.start].section;
            assert!(l.items[row.item_range.clone()]
                .iter()
                .all(|item| item.section == section));
        }
    }
    #[test]
    fn empty_sections_follow_header_policy() {
        let l = PhotoWallLayout::calculate(
            &[],
            &[PhotoWallSection {
                photo_range: 0..0,
                header_height: 70.0,
            }],
            800.0,
            100.0,
            0.0,
        );
        assert!(l.items.is_empty());
        assert_eq!(l.total_height, 70.0);
        assert!(l.visible_rows(0.0, 600.0).is_empty());
    }
    #[test]
    fn narrow_width_and_panorama_fit() {
        for width in [1.0, 30.0, 60.0, 800.0] {
            let l = layout(&[100.0, 0.01, 1.0], width, 100.0);
            assert_eq!(l.items.len(), 3);
            for item in &l.items {
                assert!(item.width > 0.0 && item.height > 0.0);
                assert!(item.x >= 0.0 && item.x + item.width <= width + 0.001);
            }
        }
    }
    #[test]
    fn gaps_never_overflow_a_narrow_viewport() {
        for width in [1.0, 43.0, 50.0] {
            let layout = layout(&[0.001; 20], width, 100.0);
            assert_eq!(layout.items.len(), 20);
            for item in &layout.items {
                assert!(
                    item.x + item.width <= width + 1e-9,
                    "gap placed item past edge: {item:?}"
                );
            }
        }
    }

    #[test]
    fn invalid_ratios_are_finite() {
        let l = layout(&[0.0, -1.0, f64::NAN, f64::INFINITY], 800.0, 100.0);
        for item in &l.items {
            assert!(item.width.is_finite() && item.height.is_finite());
            assert!((item.width / item.height - 1.0).abs() < 0.001);
        }
    }
    #[test]
    fn scaling_deep_section_anchor_keeps_fixed_headers_and_row_fraction() {
        let sections = (0..20)
            .map(|section| PhotoWallSection {
                photo_range: section * 5..(section + 1) * 5,
                header_height: 70.0,
            })
            .collect::<Vec<_>>();
        let mut wall = PhotoWallLayout::calculate(&[1.0; 100], &sections, 500.0, 100.0, 0.0);
        assert_eq!(wall.rows.len(), 20);
        assert_eq!(wall.items[wall.rows[6].item_range.start].section, 6);
        let members = wall
            .rows
            .iter()
            .map(|row| row.item_range.clone())
            .collect::<Vec<_>>();
        // Seven fixed headers (490px) + six rows (600px) + half a row (50px).
        let mut anchor = 1140.0;
        let mut width = 500.0;
        for (next_width, expected_y) in [
            (200.0, 750.0),
            (750.0, 1465.0),
            (1000.0, 1790.0),
            (400.0, 1010.0),
            (500.0, 1140.0),
        ] {
            anchor = wall.scale_photo_area(next_width / width, anchor);
            assert!(
                (anchor - expected_y).abs() < 1e-9,
                "fixed headers corrupted the anchor: {anchor} vs {expected_y}"
            );
            let row = &wall.rows[6];
            assert!(((anchor - row.y) / row.block_height - 0.5).abs() < 1e-9);
            assert_eq!(
                wall.rows
                    .iter()
                    .map(|row| row.item_range.clone())
                    .collect::<Vec<_>>(),
                members
            );
            for section in &wall.sections {
                assert!((section.first_photo_y - section.header_y - 70.0).abs() < 1e-9);
            }
            width = next_width;
        }
    }

    #[test]
    fn scaling_keeps_rows_and_maps_anchor() {
        let ratios = [1.5, 0.7, 1.0, 1.8, 0.6, 1.2, 1.3, 0.8, 1.6, 1.1];
        let sections = [
            PhotoWallSection {
                photo_range: 0..5,
                header_height: 70.0,
            },
            PhotoWallSection {
                photo_range: 5..10,
                header_height: 70.0,
            },
        ];
        let before = PhotoWallLayout::calculate(&ratios, &sections, 1400.0, 180.0, 0.0);
        let mut after = before.clone();
        let factor = 1395.0 / 1400.0;
        let anchor = before.sections[1].first_photo_y + 40.0;
        let mapped = after.scale_photo_area(factor, anchor);
        assert_eq!(before.rows.len(), after.rows.len());
        for (a, b) in before.items.iter().zip(&after.items) {
            assert_eq!(
                (a.row, a.section, a.photo_index),
                (b.row, b.section, b.photo_index)
            );
            // Whole-pixel widths and shared rounded row edges introduce at
            // most one width pixel plus one height pixel of aspect error.
            let ratio = ratios[b.photo_index];
            assert!((b.width - b.height * ratio).abs() <= 1.0 + ratio);
            assert_eq!(b.x.fract(), 0.0);
        }
        let last = after.items.last().unwrap();
        assert!((last.x + last.width - 1395.0).abs() < 1.0 || last.x + last.width <= 1395.0 + 1e-6);
        let old_row = &before.rows[before.items[5].row];
        let new_row = &after.rows[after.items[5].row];
        assert!(
            (mapped - (new_row.y + 40.0 / old_row.block_height * new_row.block_height)).abs()
                < 1e-9
        );
        assert!((after.sections[1].first_photo_y - after.sections[1].header_y - 70.0).abs() < 1e-9);
        assert!((after.total_height - after.sections[1].end_y).abs() < 1e-9);
    }

    #[test]
    fn visible_rows_match_intersections() {
        let l = layout(&[1.0; 100], 800.0, 100.0);
        for (top, bottom) in [
            (0.0, 100.0),
            (120.0, 450.0),
            (l.total_height + 1.0, l.total_height + 500.0),
        ] {
            let actual = l.visible_rows(top, bottom).collect::<Vec<_>>();
            let expected = l
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.y < bottom && r.y + r.block_height > top)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            assert_eq!(actual, expected);
        }
    }
    #[test]
    fn portrait_rows_respect_preferred_height_band() {
        let l = layout(&[0.5; 50], 800.0, 100.0);
        for row in &l.rows[..l.rows.len() - 1] {
            assert!((65.0..=120.0).contains(&row.image_height));
        }
    }
    #[test]
    fn extreme_ratios_keep_width_and_aspect_ratio() {
        let ratios = [100.0, 0.01, 4.0, 0.25];
        let l = layout(&ratios, 800.0, 100.0);
        for item in &l.items {
            assert!((item.width / item.height - ratios[item.photo_index]).abs() < 0.001);
            assert!(item.x + item.width <= 800.001);
        }
        assert!(l.rows.last().unwrap().image_height <= 100.0);
    }
    #[test]
    fn touching_edges_at_every_target_height_and_viewport() {
        for width in [43.0, 101.0, 799.0, 1000.0, 1401.0] {
            for target in [32.0, 100.0, 137.0, 240.0, 600.0] {
                let ratios = (0..200)
                    .map(|i| [0.5, 1.0, 1.5, 2.0][i % 4])
                    .collect::<Vec<_>>();
                let l = layout(&ratios, width, target);
                for row in &l.rows {
                    let items = &l.items[row.item_range.clone()];
                    assert_eq!(items[0].x, 0.0);
                    for pair in items.windows(2) {
                        assert_eq!(pair[0].x + pair[0].width, pair[1].x);
                        assert_eq!((pair[0].x + pair[0].width).round(), pair[1].x.round());
                    }
                    if row.item_range.end < l.items.len() {
                        let last = items.last().unwrap();
                        assert!((last.x + last.width - width).abs() < 1e-8);
                        assert_eq!((last.x + last.width).round(), width);
                    }
                }
                for pair in l.rows.windows(2) {
                    assert_eq!(pair[0].y + pair[0].image_height, pair[1].y);
                    assert_eq!(
                        (pair[0].y + pair[0].image_height).round(),
                        pair[1].y.round()
                    );
                }
                let incomplete = layout(&[0.5, 1.0], 2000.0, target);
                assert_eq!(incomplete.items[0].x, 0.0);
                assert_eq!(incomplete.rows[0].image_height, target);
            }
        }
    }

    #[test]
    fn large_collection_geometry_and_lookup() {
        for count in [14_361, 50_000] {
            let ratios = (0..count)
                .map(|i| [0.5, 1.0, 1.5, 2.0][i % 4])
                .collect::<Vec<_>>();
            let l = layout(&ratios, 1400.0, 160.0);
            assert_eq!(l.items.len(), count);
            for index in [0, count / 2, count - 1] {
                let item = l.item(index).unwrap();
                assert_eq!(item.photo_index, index);
                let rows = l.visible_rows(item.y, item.y + 600.0);
                assert!(rows.contains(&item.row));
                assert!(rows.len() < 20);
            }
        }
    }
}

#[cfg(test)]
mod masonry_resize_tests {
    use super::*;

    fn column_members(layout: &PhotoWallLayout) -> Vec<Vec<usize>> {
        layout
            .masonry_columns
            .iter()
            .map(|column| {
                column
                    .iter()
                    .map(|&row| layout.items[row].photo_index)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn masonry_one_pixel_resize_moves_all_visible_columns_coherently() {
        for count in [3_086, 20_000] {
            let ratios = (0..count)
                .map(|i| [0.5, 1.0, 1.5, 2.0][i % 4])
                .collect::<Vec<_>>();
            let sections = [PhotoWallSection {
                photo_range: 0..count,
                header_height: 0.0,
            }];
            let original = PhotoWallLayout::calculate_masonry(&ratios, &sections, 997, 100);
            for depth in [0.0, 0.4, 0.9] {
                let top = original.total_height * depth;
                let visible = original.visible_row_indices(top, top + 600.0);
                let mut resized = original.clone();
                let mapped = resized.resize_masonry(998, top).unwrap();
                assert_eq!(column_members(&resized), column_members(&original));
                let worst = visible
                    .iter()
                    .map(|&row| {
                        let item = &original.items[row];
                        (resized.item(item.photo_index).unwrap().y - mapped - (item.y - top)).abs()
                    })
                    .fold(0.0, f64::max);
                assert!(worst <= 3.0, "count={count} depth={depth}: one-pixel resize moved visible photos by {worst}px");
            }
        }
    }

    #[test]
    fn masonry_repeated_resize_uses_ideal_edges_without_deep_drift() {
        let ratios = (0..3_086)
            .map(|i| [0.5, 1.0, 1.5, 2.0][i % 4])
            .collect::<Vec<_>>();
        let sections = (0..4)
            .map(|section| PhotoWallSection {
                photo_range: section * 772..((section + 1) * 772).min(ratios.len()),
                header_height: 70.0,
            })
            .collect::<Vec<_>>();
        let original = PhotoWallLayout::calculate_masonry(&ratios, &sections, 997, 100);
        for depth in [0.4, 0.9] {
            let mut resized = original.clone();
            let top = original.total_height * depth;
            let mut mapped = top;
            for width in (997..=1103).chain((997..1103).rev()) {
                mapped = resized.resize_masonry(width, mapped).unwrap();
                assert_eq!(column_members(&resized), column_members(&original));
                for section in &resized.sections {
                    assert_eq!(section.first_photo_y - section.header_y, 70.0);
                }
                for column in &resized.masonry_columns {
                    for pair in column.windows(2) {
                        let a = &resized.items[pair[0]];
                        let b = &resized.items[pair[1]];
                        if a.section == b.section {
                            assert_eq!(b.y - a.y - a.height, 8.0);
                        }
                    }
                }
            }
            assert!(
                (mapped - top).abs() < 2.0,
                "deep resize round trip drifted by {}px",
                mapped - top
            );
            for before in &original.items {
                let after = resized.item(before.photo_index).unwrap();
                assert_eq!(
                    (after.x, after.y, after.width, after.height),
                    (before.x, before.y, before.width, before.height)
                );
            }
        }
    }

    #[test]
    fn masonry_short_column_tail_maps_monotonically_and_round_trips() {
        for (viewport, preferred, resized_width, ratio, point) in
            [(224, 100, 124, 0.95, 174.0), (997, 500, 701, 0.98, 565.0)]
        {
            let ratios = [1.0, ratio, 1.0, 1.0];
            let sections = [
                PhotoWallSection {
                    photo_range: 0..2,
                    header_height: 70.0,
                },
                PhotoWallSection {
                    photo_range: 2..4,
                    header_height: 70.0,
                },
            ];
            let original =
                PhotoWallLayout::calculate_masonry(&ratios, &sections, viewport, preferred);
            let boundary = original.sections[0].end_y;
            let mut resized = original.clone();
            let mapped = resized.resize_masonry(resized_width, point).unwrap();
            let mut boundary_layout = original.clone();
            let mapped_boundary = boundary_layout
                .resize_masonry(resized_width, boundary)
                .unwrap();
            assert!(
                mapped < mapped_boundary,
                "tail point crossed its section boundary: {mapped} >= {mapped_boundary}"
            );
            let restored = resized.resize_masonry(viewport, mapped).unwrap();
            assert!(
                (restored - point).abs() < 1e-9,
                "tail anchor drifted on reversal: {point} -> {mapped} -> {restored}"
            );
        }
    }

    #[test]
    fn masonry_empty_sections_and_extreme_ratios_survive_resize() {
        let ratios = [1.5, 1.0, 100.0, f64::NAN, 0.0, 0.0001];
        let sections = [
            PhotoWallSection {
                photo_range: 0..1,
                header_height: 0.0,
            },
            PhotoWallSection {
                photo_range: 1..1,
                header_height: 0.0,
            },
            PhotoWallSection {
                photo_range: 1..3,
                header_height: 70.0,
            },
            PhotoWallSection {
                photo_range: 3..3,
                header_height: 70.0,
            },
            PhotoWallSection {
                photo_range: 3..6,
                header_height: 0.0,
            },
        ];
        let original = PhotoWallLayout::calculate_masonry(&ratios, &sections, 997, 100);
        let mut resized = original.clone();
        for width in [998, 1103, 701, 997] {
            resized.resize_masonry(width, 0.0).unwrap();
            for bounds in &resized.sections {
                assert!(
                    bounds.end_y >= bounds.first_photo_y,
                    "empty section moved backwards"
                );
            }
            for item in &resized.items {
                assert!(item.height >= 1.0 && item.height.is_finite());
                assert!(item.y + item.height <= resized.sections[item.section].end_y);
                assert!(item.x + item.width <= width as f64 - 8.0);
            }
        }
        for before in &original.items {
            let after = resized.item(before.photo_index).unwrap();
            assert_eq!(
                (after.x, after.y, after.width, after.height),
                (before.x, before.y, before.width, before.height)
            );
        }
    }

    #[test]
    fn masonry_resize_maps_header_offsets_and_photo_fractions() {
        let sections = [
            PhotoWallSection {
                photo_range: 0..100,
                header_height: 70.0,
            },
            PhotoWallSection {
                photo_range: 100..200,
                header_height: 70.0,
            },
        ];
        let original = PhotoWallLayout::calculate_masonry(&[0.5; 200], &sections, 997, 100);
        let tile = &original.items[original.masonry_columns[0][6]];
        let points = [
            original.sections[1].header_y + 35.0,
            tile.y + tile.height * 0.6,
            tile.y + tile.height + 4.0,
            original.total_height,
        ];
        for point in points {
            let mut resized = original.clone();
            let mapped = resized.resize_masonry(1103, point).unwrap();
            if point == points[0] {
                assert_eq!(mapped, resized.sections[1].header_y + 35.0);
            } else if point == points[1] {
                let after = resized.item(tile.photo_index).unwrap();
                assert!((mapped - after.y - after.height * 0.6).abs() < 1e-9);
            } else if point == points[2] {
                let after = resized.item(tile.photo_index).unwrap();
                assert_eq!(mapped, after.y + after.height + 4.0);
            } else {
                assert_eq!(mapped, resized.total_height);
            }
        }
    }

    #[test]
    fn resizing_preserves_columns_gaps_aspects_and_round_trip_geometry() {
        let ratios = (0..2000)
            .map(|i| [0.5, 1.0, 1.5, 2.0][i % 4])
            .collect::<Vec<_>>();
        let sections = [
            PhotoWallSection {
                photo_range: 0..1000,
                header_height: 32.0,
            },
            PhotoWallSection {
                photo_range: 1000..2000,
                header_height: 32.0,
            },
        ];
        let original = PhotoWallLayout::calculate_masonry(&ratios, &sections, 997, 100);
        let mut layout = original.clone();
        let original_columns = original
            .masonry_columns
            .iter()
            .map(|rows| {
                rows.iter()
                    .map(|&row| original.items[row].photo_index)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let photo = 0;
        let fraction = 13.0 / layout.item(photo).unwrap().height;
        let mut anchor =
            layout.item(photo).unwrap().y + layout.item(photo).unwrap().height * fraction;
        for width in [992, 1103, 701, 997] {
            anchor = layout.resize_masonry(width, anchor).unwrap();
            assert_eq!(layout.masonry_columns.len(), original_columns.len());
            for (column, rows) in layout.masonry_columns.iter().enumerate() {
                assert_eq!(
                    rows.iter()
                        .map(|&row| layout.items[row].photo_index)
                        .collect::<Vec<_>>(),
                    original_columns[column]
                );
                for pair in rows.windows(2) {
                    let a = &layout.items[pair[0]];
                    let b = &layout.items[pair[1]];
                    if a.section == b.section {
                        assert_eq!(b.y - a.y - a.height, 8.0);
                    }
                }
            }
            let item = layout.item(photo).unwrap();
            assert!((item.y + item.height * fraction - anchor).abs() < 1.0);
            for item in &layout.items {
                for value in [item.x, item.y, item.width, item.height] {
                    assert_eq!(value.fract(), 0.0);
                }
                assert!(
                    (item.width - item.height * ratios[item.photo_index]).abs()
                        <= 1.0 + ratios[item.photo_index]
                );
                assert!(item.x >= 8.0 && item.x + item.width <= width as f64 - 8.0);
            }
            let last = layout
                .items
                .iter()
                .map(|item| item.x + item.width)
                .fold(0.0_f64, f64::max);
            assert_eq!(last, width as f64 - 8.0);
        }
        for photo in 0..ratios.len() {
            let before = original.item(photo).unwrap();
            let after = layout.item(photo).unwrap();
            assert_eq!(
                (before.x, before.y, before.width, before.height),
                (after.x, after.y, after.width, after.height)
            );
        }
    }

    #[test]
    fn very_narrow_resize_requests_a_repack_without_mutating_geometry() {
        let mut layout = PhotoWallLayout::calculate_masonry(
            &[1.0; 20],
            &[PhotoWallSection {
                photo_range: 0..20,
                header_height: 0.0,
            }],
            997,
            100,
        );
        let height = layout.total_height;
        assert_eq!(layout.resize_masonry(20, 0.0), None);
        assert_eq!(layout.total_height, height);
        assert_eq!(layout.viewport_width, 997.0);
    }

    /// Left/Right move to the tile beside the current one on screen, never
    /// to the next photo in order when Masonry put that one columns away.
    #[test]
    fn masonry_left_right_move_to_the_tile_beside() {
        let count = 400;
        let ratios = (0..count)
            .map(|i| [0.5, 1.0, 1.5, 0.75, 2.0][i % 5])
            .collect::<Vec<_>>();
        let sections = [PhotoWallSection {
            photo_range: 0..count,
            header_height: 0.0,
        }];
        let layout = PhotoWallLayout::calculate_masonry(&ratios, &sections, 1000, 200);
        let columns = column_members(&layout);
        assert!(
            columns.len() >= 3,
            "need several columns, got {}",
            columns.len()
        );
        let column_of = |photo: usize| columns.iter().position(|c| c.contains(&photo)).unwrap();
        let middle = |photo: usize| {
            let item = layout.item(photo).unwrap();
            item.y + item.height * 0.5
        };

        let mut order_differs = false;
        for photo in 0..count {
            let column = column_of(photo);
            if photo + 1 < count && layout.masonry_horizontal_neighbor(photo, 1) != Some(photo + 1)
            {
                order_differs = true;
            }
            for direction in [-1, 1] {
                let next = layout.masonry_horizontal_neighbor(photo, direction);
                let beside = if direction < 0 {
                    column.checked_sub(1)
                } else {
                    Some(column + 1).filter(|&c| c < columns.len())
                };
                match beside {
                    Some(target) => {
                        let next = next.expect("a column beside always has a tile");
                        assert_eq!(column_of(next), target, "photo {photo} dir {direction}");
                        let distance = (middle(next) - middle(photo)).abs();
                        assert!(columns[target]
                            .iter()
                            .all(|&other| (middle(other) - middle(photo)).abs() >= distance));
                    }
                    // Past the edge: the next line in reading order.
                    None if direction > 0 => {
                        if let Some(next) = next {
                            assert_eq!(column_of(next), 0);
                            assert!(middle(next) > middle(photo));
                        }
                    }
                    None => {
                        if let Some(next) = next {
                            assert_eq!(column_of(next), columns.len() - 1);
                            assert!(middle(next) < middle(photo));
                        }
                    }
                }
            }
        }
        // The case from the bug: the next photo in order is not the tile
        // beside, so stepping by order looked like the selection jumped.
        assert!(order_differs);
        // Right from the top-left tile walks along the top line.
        let first = columns[0][0];
        assert_eq!(
            column_of(layout.masonry_horizontal_neighbor(first, 1).unwrap()),
            1
        );
    }
}

#[cfg(test)]
mod honeycomb_tests {
    use super::*;
    #[test]
    fn honeycomb_edge_rows_use_unique_collection_photos() {
        for gap in [0.0, 2.0] {
            for width in [60, 220, 560, 1000, 1600] {
                for zoom in [100, 180, 300] {
                    let l = PhotoWallLayout::calculate_honeycomb(
                        1000,
                        &[PhotoWallSection {
                            photo_range: 0..1000,
                            header_height: 0.0,
                        }],
                        width,
                        zoom,
                        gap,
                    );
                    let first = &l.items[l.rows[0].item_range.clone()];
                    assert!(first[0].x < 0.0, "preceding clipped photo is missing");
                    assert!(
                        first.last().unwrap().x + first.last().unwrap().width > width as f64,
                        "following clipped photo is missing"
                    );
                    assert_eq!(l.rows[0].item_range.len(), l.rows[1].item_range.len() + 1);
                    assert_eq!(
                        l.items
                            .iter()
                            .map(|item| item.photo_index)
                            .collect::<Vec<_>>(),
                        (0..1000).collect::<Vec<_>>()
                    );
                    if gap == 0.0 {
                        for row in &l.rows[1..5] {
                            let y = row.y + row.image_height * 0.5;
                            for x in [0.01, width as f64 - 0.01] {
                                assert!(
                                    l.items.iter().any(|item| super::super::honeycomb::contains(
                                        item.width,
                                        item.height,
                                        0,
                                        x - item.x,
                                        y - item.y
                                    )),
                                    "borderless edge hole"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn honeycomb_sections_order_bounds_and_visibility() {
        for count in [0, 1, 2, 17, 10_001] {
            let sections = vec![
                PhotoWallSection {
                    photo_range: 0..count / 2,
                    header_height: 70.0,
                },
                PhotoWallSection {
                    photo_range: count / 2..count,
                    header_height: 70.0,
                },
            ];
            for width in [1, 60, 250, 800, 1600] {
                let l = PhotoWallLayout::calculate_honeycomb(count, &sections, width, 180, 2.0);
                assert_eq!(l.items.len(), count);
                assert_eq!(l.sections.len(), 2);
                for (i, item) in l.items.iter().enumerate() {
                    assert_eq!(item.photo_index, i);
                    assert!(item.x + item.width > 0.0 && item.x < width as f64);
                    assert!(item.y >= l.sections[item.section].first_photo_y);
                    assert!(item.y + item.height <= l.sections[item.section].end_y);
                }
                let top = l.total_height * 0.5;
                let bottom = top + 700.0;
                let expected = l
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.y < bottom && row.y + row.block_height > top)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                assert_eq!(l.visible_row_indices(top, bottom), expected);
            }
        }
    }
}
