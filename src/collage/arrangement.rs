//! Collage arrangement: which photo sits in which slot of the composition,
//! kept apart from Spacing. Spacing re-places the same arrangement, a dragged
//! swap exchanges two photos in it, and a restored draft rebuilds it from the
//! saved rectangles, so none of them moves a photo the user did not move.
use super::model::CollageItem;

/// A rectangle in physical canvas units: width = aspect ratio, height = 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Arrangement {
    /// Grid cells in reading order; `slots[cell]` is the item in that cell.
    Grid { slots: Vec<usize> },
    /// A guillotine split tree, root last. Split fractions never depend on
    /// Spacing, so Spacing changes only the gutters.
    Tree { nodes: Vec<Node>, gaps: Gaps },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Node {
    Photo(usize),
    Split {
        first: usize,
        second: usize,
        vertical: bool,
        fraction: f32,
    },
}

/// The gutter rule of a tree layout. Smart AI and Mosaic/Fit share one;
/// Mosaic/Fill keeps its own wider limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gaps {
    Smart,
    Fill,
}

impl Gaps {
    fn gap(self, spacing: f32) -> f32 {
        match self {
            Gaps::Smart => spacing.clamp(0.0, 0.06) * 0.65,
            Gaps::Fill => spacing.clamp(0.0, 0.08),
        }
    }

    fn cap(self) -> f32 {
        match self {
            Gaps::Smart => 0.15,
            Gaps::Fill => 0.2,
        }
    }

    pub(super) fn canvas_ratio(self, ratio: f32) -> f32 {
        match self {
            Gaps::Smart => ratio,
            Gaps::Fill => ratio.max(0.01),
        }
    }

    /// The region inside the outer margin.
    pub(super) fn root(self, ratio: f32, spacing: f32) -> Rect {
        let gap = self.gap(spacing);
        let ratio = self.canvas_ratio(ratio);
        match self {
            Gaps::Smart => Rect {
                x: gap * ratio,
                y: gap,
                w: ratio * (1.0 - 2.0 * gap),
                h: 1.0 - 2.0 * gap,
            },
            Gaps::Fill => {
                let horizontal = gap * ratio;
                Rect {
                    x: horizontal,
                    y: gap,
                    w: (ratio - horizontal * 2.0).max(0.01),
                    h: (1.0 - gap * 2.0).max(0.01),
                }
            }
        }
    }

    /// The gutter between the two halves of `rect`.
    pub(super) fn gutter(self, rect: Rect, vertical: bool, ratio: f32, spacing: f32) -> f32 {
        let gap = self.gap(spacing);
        let ratio = self.canvas_ratio(ratio);
        if vertical {
            (gap * ratio).min(rect.w * self.cap())
        } else {
            gap.min(rect.h * self.cap())
        }
    }
}

/// Split `rect` at `fraction` of the space left after the gutter.
pub(super) fn split(rect: Rect, vertical: bool, fraction: f32, gutter: f32) -> (Rect, Rect) {
    let mut a = rect;
    let mut b = rect;
    if vertical {
        a.w = (rect.w - gutter) * fraction;
        b.x = rect.x + a.w + gutter;
        b.w = rect.w - a.w - gutter;
    } else {
        a.h = (rect.h - gutter) * fraction;
        b.y = rect.y + a.h + gutter;
        b.h = rect.h - a.h - gutter;
    }
    (a, b)
}

impl Arrangement {
    pub(super) fn grid(count: usize) -> Self {
        Arrangement::Grid {
            slots: (0..count).collect(),
        }
    }

    pub(super) fn photo_count(&self) -> usize {
        match self {
            Arrangement::Grid { slots } => slots.len(),
            Arrangement::Tree { nodes, .. } => nodes
                .iter()
                .filter(|node| matches!(node, Node::Photo(_)))
                .count(),
        }
    }

    /// Put photo `first` where `second` was and the other way round.
    pub(super) fn swap(&mut self, first: usize, second: usize) {
        let place = |item: usize| match item {
            i if i == first => second,
            i if i == second => first,
            i => i,
        };
        match self {
            Arrangement::Grid { slots } => slots.iter_mut().for_each(|s| *s = place(*s)),
            Arrangement::Tree { nodes, .. } => nodes.iter_mut().for_each(|node| {
                if let Node::Photo(item) = node {
                    *item = place(*item);
                }
            }),
        }
    }

    /// Each photo's rectangle in physical units (tree layouts only).
    pub(super) fn tree_rects(
        nodes: &[Node],
        gaps: Gaps,
        count: usize,
        ratio: f32,
        spacing: f32,
    ) -> Vec<Rect> {
        let mut result = vec![Rect::default(); count];
        let mut pending = vec![(nodes.len() - 1, gaps.root(ratio, spacing))];
        while let Some((index, rect)) = pending.pop() {
            match nodes[index] {
                Node::Photo(item) => result[item] = rect,
                Node::Split {
                    first,
                    second,
                    vertical,
                    fraction,
                } => {
                    let gutter = gaps.gutter(rect, vertical, ratio, spacing);
                    let (a, b) = split(rect, vertical, fraction, gutter);
                    pending.push((first, a));
                    pending.push((second, b));
                }
            }
        }
        result
    }

    /// Write every photo's normalised rectangle. Rotation is the user's and
    /// is left alone.
    pub(super) fn place(&self, items: &mut [CollageItem], ratio: f32, spacing: f32) {
        match self {
            Arrangement::Grid { slots } => {
                let count = slots.len().max(1);
                let columns = (count as f32).sqrt().ceil() as usize;
                let rows = (count + columns - 1) / columns;
                let gap = spacing.clamp(0.0, 0.12);
                let width = (1.0 - gap * (columns + 1) as f32) / columns as f32;
                let height = (1.0 - gap * (rows + 1) as f32) / rows as f32;
                for (cell, &index) in slots.iter().enumerate() {
                    let item = &mut items[index];
                    let column = cell % columns;
                    let row = cell / columns;
                    item.x = gap + column as f32 * (width + gap);
                    item.y = gap + row as f32 * (height + gap);
                    item.width = width;
                    item.height = height;
                    item.z = cell;
                }
            }
            Arrangement::Tree { nodes, gaps } => {
                let rects = Self::tree_rects(nodes, *gaps, items.len(), ratio, spacing);
                let ratio = gaps.canvas_ratio(ratio);
                for (index, (item, rect)) in items.iter_mut().zip(rects).enumerate() {
                    match gaps {
                        Gaps::Smart => {
                            item.x = rect.x / ratio;
                            item.y = rect.y;
                            item.width = (rect.w / ratio).min(1.0 - item.x);
                            item.height = rect.h.min(1.0 - item.y);
                        }
                        Gaps::Fill => {
                            item.x = (rect.x / ratio).clamp(0.0, 1.0);
                            item.y = rect.y.clamp(0.0, 1.0);
                            item.width = (rect.w / ratio).min((1.0 - item.x).max(0.0));
                            item.height = rect.h.min((1.0 - item.y).max(0.0));
                        }
                    }
                    item.z = index;
                }
            }
        }
    }

    /// Rebuild the arrangement a draft was saved with from its rectangles.
    /// `None` when the rectangles are not this layout's (a photo was removed
    /// from the library, or the draft predates the layout's rules).
    pub(super) fn from_items(
        gaps: Option<Gaps>,
        items: &[CollageItem],
        ratio: f32,
        spacing: f32,
    ) -> Option<Self> {
        if items.is_empty() {
            return None;
        }
        let arrangement = match gaps {
            None => {
                let mut slots = (0..items.len()).collect::<Vec<_>>();
                slots.sort_by(|&a, &b| {
                    let key = |i: usize| ((items[i].y * 1000.0).round() as i64, items[i].x);
                    let (ay, ax) = key(a);
                    let (by, bx) = key(b);
                    ay.cmp(&by).then(ax.total_cmp(&bx))
                });
                Arrangement::Grid { slots }
            }
            Some(gaps) => {
                let canvas = gaps.canvas_ratio(ratio);
                let rects = items
                    .iter()
                    .map(|item| Rect {
                        x: item.x * canvas,
                        y: item.y,
                        w: item.width * canvas,
                        h: item.height,
                    })
                    .collect::<Vec<_>>();
                let mut nodes = Vec::with_capacity(items.len() * 2);
                let all = (0..items.len()).collect::<Vec<_>>();
                rebuild(&rects, &all, gaps, ratio, spacing, &mut nodes)?;
                Arrangement::Tree { nodes, gaps }
            }
        };
        let mut placed = items.to_vec();
        arrangement.place(&mut placed, ratio, spacing);
        let matches = placed.iter().zip(items).all(|(p, s)| {
            (p.x - s.x).abs() < 0.002
                && (p.y - s.y).abs() < 0.002
                && (p.width - s.width).abs() < 0.002
                && (p.height - s.height).abs() < 0.002
        });
        matches.then_some(arrangement)
    }
}

fn bounds(rects: &[Rect], members: &[usize]) -> Rect {
    let left = members
        .iter()
        .map(|&i| rects[i].x)
        .fold(f32::INFINITY, f32::min);
    let top = members
        .iter()
        .map(|&i| rects[i].y)
        .fold(f32::INFINITY, f32::min);
    let right = members
        .iter()
        .map(|&i| rects[i].x + rects[i].w)
        .fold(f32::NEG_INFINITY, f32::max);
    let bottom = members
        .iter()
        .map(|&i| rects[i].y + rects[i].h)
        .fold(f32::NEG_INFINITY, f32::max);
    Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

/// Find a straight cut through `members`, recurse, push the node, return its
/// index. Fails when no cut separates the rectangles.
fn rebuild(
    rects: &[Rect],
    members: &[usize],
    gaps: Gaps,
    ratio: f32,
    spacing: f32,
    nodes: &mut Vec<Node>,
) -> Option<usize> {
    if members.len() == 1 {
        nodes.push(Node::Photo(members[0]));
        return Some(nodes.len() - 1);
    }
    let region = bounds(rects, members);
    const EPSILON: f32 = 0.0005;
    for vertical in [true, false] {
        let start = |r: &Rect| if vertical { r.x } else { r.y };
        let end = |r: &Rect| if vertical { r.x + r.w } else { r.y + r.h };
        let mut sorted = members.to_vec();
        sorted.sort_by(|&a, &b| start(&rects[a]).total_cmp(&start(&rects[b])));
        let mut reach = f32::NEG_INFINITY;
        for cut in 1..sorted.len() {
            reach = reach.max(end(&rects[sorted[cut - 1]]));
            let rest = sorted[cut..]
                .iter()
                .map(|&i| start(&rects[i]))
                .fold(f32::INFINITY, f32::min);
            if reach > rest + EPSILON {
                continue;
            }
            let (first, second) = sorted.split_at(cut);
            let first_bounds = bounds(rects, first);
            let gutter = gaps.gutter(region, vertical, ratio, spacing);
            let (extent, part) = if vertical {
                (region.w, first_bounds.w)
            } else {
                (region.h, first_bounds.h)
            };
            let fraction = part / (extent - gutter).max(f32::EPSILON);
            let first = rebuild(rects, first, gaps, ratio, spacing, nodes)?;
            let second = rebuild(rects, second, gaps, ratio, spacing, nodes)?;
            nodes.push(Node::Split {
                first,
                second,
                vertical,
                fraction,
            });
            return Some(nodes.len() - 1);
        }
    }
    None
}
