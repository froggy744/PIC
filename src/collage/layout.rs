use super::arrangement::{split, Arrangement, Gaps, Node, Rect};
use super::model::{CollageProject, LayoutKind};

/// Full solve: choose a new arrangement for the layout and place it. Layout,
/// canvas, Fit/Fill, selection changes and Shuffle. A photo's turn in its
/// tile is the user's and survives; the solve uses the turned shape.
pub fn apply(project: &mut CollageProject) {
    project.arrangement = None;
    if project.items.is_empty() {
        return;
    }
    let arrangement = match project.layout {
        LayoutKind::Grid => Arrangement::grid(project.items.len()),
        // A fitted photo cannot fill an arbitrary tile without letterboxing.
        // Use the aspect-aware packer so the tiles are shaped around the
        // selected photos instead of leaving large white holes.
        LayoutKind::Mosaic if project.keep_photo_aspect => {
            super::smart_mosaic::fit_mosaic_arrangement(project)
        }
        LayoutKind::Mosaic => mosaic(project),
        LayoutKind::SmartMosaic => super::smart_mosaic::arrangement(project),
    };
    place(project, arrangement);
}

/// Lightweight slider path: keep the arrangement, change only the gutters.
/// Falls back to a full solve only when there is no arrangement for these
/// photos (a draft whose rectangles could not be read back).
pub fn apply_spacing(project: &mut CollageProject) {
    match project.arrangement.take() {
        Some(arrangement) if arrangement.photo_count() == project.items.len() => {
            place(project, arrangement);
            if super::smart_mosaic::trace_enabled() {
                eprintln!(
                    "PIC_COLLAGE_TRACE spacing_topology=reused layout={:?} spacing={:.4} photos={}",
                    project.layout,
                    project.spacing,
                    project.items.len()
                );
            }
        }
        _ => apply(project),
    }
}

/// The gutter rule of the project's layout; `None` for Grid.
pub(super) fn gaps(project: &CollageProject) -> Option<Gaps> {
    match project.layout {
        LayoutKind::Grid => None,
        LayoutKind::Mosaic if !project.keep_photo_aspect => Some(Gaps::Fill),
        LayoutKind::Mosaic | LayoutKind::SmartMosaic => Some(Gaps::Smart),
    }
}

pub(super) fn place(project: &mut CollageProject, arrangement: Arrangement) {
    let ratio = project.effective_aspect_ratio();
    arrangement.place(&mut project.items, ratio, project.spacing);
    project.arrangement = Some(arrangement);
}

fn mosaic(project: &CollageProject) -> Arrangement {
    let count = project.items.len();
    let ratio = project.effective_aspect_ratio();
    // Work in physical canvas coordinates (width = aspect, height = 1.0).
    // Splitting a region consumes the gap at the split, so every leaf is
    // packed into one rectangle without overlap or cumulative drift.
    let indices = (0..count).collect::<Vec<_>>();
    let mut nodes = Vec::with_capacity(count * 2);
    let root = Gaps::Fill.root(ratio, project.spacing);
    split_mosaic_region(project, &indices, root, ratio, &mut nodes);
    Arrangement::Tree {
        nodes,
        gaps: Gaps::Fill,
    }
}

fn split_mosaic_region(
    project: &CollageProject,
    indices: &[usize],
    region: Rect,
    ratio: f32,
    nodes: &mut Vec<Node>,
) -> usize {
    if indices.len() == 1 {
        nodes.push(Node::Photo(indices[0]));
        return nodes.len() - 1;
    }
    let (width, height) = (region.w, region.h);
    let target = if indices.len() >= 4 { 0.58 } else { 0.5 };
    let mut best = (f32::INFINITY, true, 1, 0.5);
    for split_vertical in [true, false] {
        let total_weight = indices
            .iter()
            .map(|&index| mosaic_weight(&project.items[index], split_vertical))
            .sum::<f32>();
        let mut accumulated = 0.0;
        for split_at in 1..indices.len() {
            accumulated += mosaic_weight(&project.items[indices[split_at - 1]], split_vertical);
            let weighted_fraction = accumulated / total_weight.max(0.01);
            let first_fraction = mosaic_split_fraction(
                weighted_fraction,
                target,
                indices.len(),
                project.keep_photo_aspect,
            );
            let gutter = Gaps::Fill.gutter(region, split_vertical, ratio, project.spacing);
            let (first, second) = split(region, split_vertical, first_fraction, gutter);
            let crop_cost = region_crop_cost(project, &indices[..split_at], first.w / first.h)
                + region_crop_cost(project, &indices[split_at..], second.w / second.h);
            let balance_cost = (first_fraction - target).abs() * 0.12;
            let orientation_cost = if (width / height >= 1.15) == split_vertical {
                0.0
            } else {
                0.04
            };
            let score = crop_cost + balance_cost + orientation_cost;
            if score < best.0 {
                best = (score, split_vertical, split_at, first_fraction);
            }
        }
    }
    let (_, vertical, best_split, fraction) = best;
    let gutter = Gaps::Fill.gutter(region, vertical, ratio, project.spacing);
    let (first_region, second_region) = split(region, vertical, fraction, gutter);
    let (first, second) = indices.split_at(best_split);
    let first = split_mosaic_region(project, first, first_region, ratio, nodes);
    let second = split_mosaic_region(project, second, second_region, ratio, nodes);
    nodes.push(Node::Split {
        first,
        second,
        vertical,
        fraction,
    });
    nodes.len() - 1
}

fn mosaic_weight(item: &super::model::CollageItem, vertical: bool) -> f32 {
    let aspect = item.shown_aspect().max(0.1);
    if vertical {
        aspect
    } else {
        1.0 / aspect
    }
}

fn mosaic_split_fraction(
    weighted_fraction: f32,
    target: f32,
    item_count: usize,
    keep_photo_aspect: bool,
) -> f32 {
    let feature_target = if item_count == 2 && !keep_photo_aspect {
        0.65
    } else {
        target
    };
    let bias = if keep_photo_aspect {
        0.08
    } else if item_count == 2 {
        0.65
    } else {
        0.25
    };
    (weighted_fraction * (1.0 - bias) + feature_target * bias).clamp(0.28, 0.72)
}

fn region_crop_cost(project: &CollageProject, indices: &[usize], tile_ratio: f32) -> f32 {
    indices
        .iter()
        .map(|&index| {
            let source_ratio = project.items[index].shown_aspect().max(0.1);
            let mismatch = (tile_ratio.max(0.01) / source_ratio).ln().abs();
            let weight = if project.keep_photo_aspect { 5.0 } else { 1.0 };
            let extreme_penalty = if project.keep_photo_aspect && mismatch > 1.2 {
                100.0
            } else {
                0.0
            };
            weight * (mismatch * mismatch + (mismatch - 0.8).max(0.0) * 2.0) + extreme_penalty
        })
        .sum()
}

pub(crate) fn next_unit(state: &mut u64) -> f32 {
    *state = state
        .wrapping_mul(2862933555777941757)
        .wrapping_add(3037000493);
    ((*state >> 11) as f64 / ((1u64 << 53) - 1) as f64) as f32
}

pub(super) fn mixed_seed(seed: u64, index: u64) -> u64 {
    let mut value = seed ^ index.wrapping_mul(0x9e3779b97f4a7c15);
    value ^= value >> 30;
    value = value.wrapping_mul(0xbf58476d1ce4e5b9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collage::model::{CollageItem, CollageOrientation, CollagePhoto};

    fn project(count: usize, layout: LayoutKind, seed: u64) -> CollageProject {
        CollageProject {
            aspect: crate::collage::model::AspectRatio::SixteenNine,
            custom_aspect: 16.0 / 9.0,
            orientation: crate::collage::model::CollageOrientation::Landscape,
            background: crate::collage::model::Background::White,
            border: crate::collage::model::PhotoBorder::None,
            border_width: crate::collage::model::MIN_BORDER_WIDTH,
            border_gap: 0.0,
            border_opacity: 1.0,
            round_corners: false,
            corner_radius: 0.06,
            layout,
            keep_photo_aspect: true,
            spacing: 0.02,
            seed,
            arrangement: None,
            items: (0..count)
                .map(|id| CollageItem {
                    photo: CollagePhoto {
                        id: id as i64,
                        folder_id: None,
                        path: String::new(),
                        filename: String::new(),
                        thumbnail_path: None,
                        mtime: 0,
                        size_bytes: 0,
                        library_rotation: 0,
                        edit_recipe: String::new(),
                        aspect_ratio: 1.5,
                        visual_weight: 0.5,
                        source_long_edge: 0,
                    },
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                    rotation: 0.0,
                    z: id,
                })
                .collect(),
        }
    }

    fn inside(project: &CollageProject) -> bool {
        project.items.iter().all(|item| {
            item.x >= 0.0
                && item.y >= 0.0
                && item.width >= 0.0
                && item.height >= 0.0
                && item.x + item.width <= 1.0 + f32::EPSILON
                && item.y + item.height <= 1.0 + f32::EPSILON
        })
    }

    fn overlaps(left: &CollageItem, right: &CollageItem) -> bool {
        left.x < right.x + right.width
            && right.x < left.x + left.width
            && left.y < right.y + right.height
            && right.y < left.y + left.height
    }

    #[test]
    fn grid_items_stay_inside_canvas() {
        let mut project = project(17, LayoutKind::Grid, 1);
        project.relayout();
        assert!(inside(&project));
    }

    #[test]
    fn smart_canvas_matches_the_selected_photos_orientation() {
        let mut project = project(4, LayoutKind::SmartMosaic, 1);
        for item in &mut project.items {
            item.photo.aspect_ratio = 0.56;
        }
        project.choose_smart_canvas();
        assert_eq!(
            project.orientation,
            crate::collage::model::CollageOrientation::Portrait
        );
        assert_eq!(
            project.aspect,
            crate::collage::model::AspectRatio::SixteenNine
        );

        for item in &mut project.items {
            item.photo.aspect_ratio = 1.5;
        }
        project.choose_smart_canvas();
        assert_eq!(
            project.orientation,
            crate::collage::model::CollageOrientation::Landscape
        );
        assert_eq!(project.aspect, crate::collage::model::AspectRatio::ThreeTwo);
    }

    #[test]
    fn shuffle_changes_grid_photo_order() {
        let mut project = project(8, LayoutKind::Grid, 1);
        let original = project
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect::<Vec<_>>();
        project.shuffle();
        let shuffled = project
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect::<Vec<_>>();
        assert_ne!(original, shuffled);
    }

    #[test]
    fn shuffle_changes_mosaic_photo_order() {
        let mut project = project(8, LayoutKind::Mosaic, 1);
        let original = project
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect::<Vec<_>>();
        project.shuffle();
        let shuffled = project
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect::<Vec<_>>();
        assert_ne!(original, shuffled);
    }

    #[test]
    fn mosaic_items_do_not_overlap_and_stay_inside_canvas() {
        let mut project = project(23, LayoutKind::Mosaic, 7);
        project.relayout();
        assert!(inside(&project));
        for (index, item) in project.items.iter().enumerate() {
            assert!(project.items[index + 1..]
                .iter()
                .all(|other| !overlaps(item, other)));
        }
    }

    #[test]
    fn mosaic_portrait_fills_the_usable_canvas() {
        let mut project = project(7, LayoutKind::Mosaic, 7);
        project.orientation = CollageOrientation::Portrait;
        project.relayout();
        assert!(inside(&project));
        assert!(
            project
                .items
                .iter()
                .map(|item| item.width * item.height)
                .sum::<f32>()
                > 0.80
        );
    }

    #[test]
    fn mosaic_landscape_has_packed_varied_tiles() {
        let mut project = project(6, LayoutKind::Mosaic, 7);
        project.keep_photo_aspect = false;
        project.relayout();
        assert!(inside(&project));
        assert!(
            project
                .items
                .iter()
                .map(|item| item.width * item.height)
                .sum::<f32>()
                > 0.80
        );
        let widths = project
            .items
            .iter()
            .map(|item| item.width)
            .collect::<Vec<_>>();
        let heights = project
            .items
            .iter()
            .map(|item| item.height)
            .collect::<Vec<_>>();
        assert!(
            widths.iter().copied().fold(0.0, f32::max)
                > widths.iter().copied().fold(f32::INFINITY, f32::min) * 1.4
                || heights.iter().copied().fold(0.0, f32::max)
                    > heights.iter().copied().fold(f32::INFINITY, f32::min) * 1.4
        );
    }

    #[test]
    fn mosaic_mixed_photo_aspects_stays_packed() {
        let mut project = project(8, LayoutKind::Mosaic, 7);
        for (index, item) in project.items.iter_mut().enumerate() {
            item.photo.aspect_ratio = [0.55, 1.9, 0.75, 1.4, 2.1, 0.65, 1.1, 1.8][index];
        }
        project.relayout();
        assert!(inside(&project));
        for (index, item) in project.items.iter().enumerate() {
            assert!(project.items[index + 1..]
                .iter()
                .all(|other| !overlaps(item, other)));
        }
    }

    #[test]
    fn mosaic_mixed_photo_crop_cost_is_bounded() {
        let mut project = project(8, LayoutKind::Mosaic, 7);
        for (index, item) in project.items.iter_mut().enumerate() {
            item.photo.aspect_ratio = [0.55, 1.9, 0.75, 1.4, 2.1, 0.65, 1.1, 1.8][index];
        }
        project.relayout();
        let canvas_ratio = project.effective_aspect_ratio();
        let costs = project.items.iter().map(|item| {
            let tile_ratio = item.width * canvas_ratio / item.height.max(0.01);
            let mismatch = (tile_ratio / item.photo.aspect_ratio.max(0.1)).ln().abs();
            mismatch * mismatch + (mismatch - 0.8).max(0.0) * 2.0
        });
        let costs = costs.collect::<Vec<_>>();
        assert!((costs.iter().sum::<f32>() / costs.len() as f32) < 1.0);
        assert!(costs.iter().all(|cost| *cost < 2.5));
    }

    #[test]
    fn keeping_photo_aspect_reduces_average_mismatch() {
        let mut normal = project(8, LayoutKind::Mosaic, 7);
        let aspects = [0.55, 1.9, 0.75, 1.4, 2.1, 0.65, 1.1, 1.8];
        for (item, aspect) in normal.items.iter_mut().zip(aspects) {
            item.photo.aspect_ratio = aspect;
        }
        normal.keep_photo_aspect = false;
        normal.relayout();

        let mut kept = normal.clone();
        kept.keep_photo_aspect = true;
        kept.relayout();

        let average_mismatch = |project: &CollageProject| {
            project
                .items
                .iter()
                .map(|item| {
                    let tile_ratio =
                        item.width * project.effective_aspect_ratio() / item.height.max(0.01);
                    (tile_ratio / item.photo.aspect_ratio.max(0.1)).ln().abs()
                })
                .sum::<f32>()
                / project.items.len() as f32
        };
        assert!(average_mismatch(&kept) < average_mismatch(&normal));
    }

    #[test]
    fn nine_photo_mosaic_has_variable_tile_sizes() {
        let mut project = project(9, LayoutKind::Mosaic, 7);
        project.relayout();
        let smallest_width = project
            .items
            .iter()
            .map(|item| item.width)
            .fold(f32::INFINITY, f32::min);
        let smallest_height = project
            .items
            .iter()
            .map(|item| item.height)
            .fold(f32::INFINITY, f32::min);
        assert!(project.items.iter().any(|item| {
            item.width > smallest_width * 1.5 || item.height > smallest_height * 1.5
        }));
    }

    #[test]
    fn layout_random_values_are_normalized() {
        let mut state = 42;
        for _ in 0..1000 {
            let value = next_unit(&mut state);
            assert!((0.0..=1.0).contains(&value));
        }
    }

    #[test]
    fn orientation_changes_effective_ratio_without_changing_base_ratio() {
        let mut project = project(3, LayoutKind::Mosaic, 7);
        project.aspect = crate::collage::model::AspectRatio::ThreeTwo;
        project.orientation = CollageOrientation::Landscape;
        assert!((project.effective_aspect_ratio() - 3.0 / 2.0).abs() < f32::EPSILON);

        project.orientation = CollageOrientation::Portrait;
        assert!((project.effective_aspect_ratio() - 2.0 / 3.0).abs() < f32::EPSILON);
        assert_eq!(project.aspect, crate::collage::model::AspectRatio::ThreeTwo);
    }

    fn smart_project(count: usize, portrait_canvas: bool) -> CollageProject {
        let mut project = project(count, LayoutKind::SmartMosaic, 42);
        let aspects = [0.48, 2.35, 0.62, 1.75, 0.78, 1.35, 2.05, 0.55, 1.1];
        for (index, item) in project.items.iter_mut().enumerate() {
            item.photo.aspect_ratio = aspects[index % aspects.len()];
        }
        if portrait_canvas {
            project.orientation = CollageOrientation::Portrait;
        }
        project
    }

    fn assert_valid_smart_layout(project: &CollageProject) {
        assert!(inside(project));
        for (index, item) in project.items.iter().enumerate() {
            assert!(project.items[index + 1..]
                .iter()
                .all(|other| !overlaps(item, other)));
        }
        let used = project
            .items
            .iter()
            .map(|item| item.width * item.height)
            .sum::<f32>();
        assert!(used > 0.78, "too much unused canvas: {used}");
        let mismatch = project
            .items
            .iter()
            .map(|item| {
                let tile = item.width * project.effective_aspect_ratio() / item.height.max(0.001);
                (tile / item.photo.aspect_ratio).ln().abs()
            })
            .sum::<f32>()
            / project.items.len() as f32;
        assert!(mismatch < 0.95, "average aspect mismatch: {mismatch}");
    }

    #[test]
    fn smart_mosaic_handles_mixed_sets_and_canvas_orientations() {
        for &(count, portrait) in &[(3, false), (7, false), (9, true), (16, false), (18, true)] {
            let mut project = smart_project(count, portrait);
            project.relayout();
            assert_valid_smart_layout(&project);
        }
    }

    #[test]
    fn smart_mosaic_is_deterministic_and_shuffle_changes_the_composition() {
        let mut first = smart_project(9, false);
        let mut second = first.clone();
        first.relayout();
        second.relayout();
        let geometry = |project: &CollageProject| {
            project
                .items
                .iter()
                .map(|i| {
                    (
                        i.photo.id,
                        i.x.to_bits(),
                        i.y.to_bits(),
                        i.width.to_bits(),
                        i.height.to_bits(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(geometry(&first), geometry(&second));
        let before = geometry(&first);
        first.shuffle();
        assert_valid_smart_layout(&first);
        assert_ne!(before, geometry(&first));
    }

    #[test]
    fn smart_and_mosaic_fit_spacing_changes_keep_original_composition() {
        // Reproduces the Fedora trace: the old search changed the hero photo
        // for a 0.0008 change in Spacing even though the canvas stayed 426x426.
        for layout in [LayoutKind::SmartMosaic, LayoutKind::Mosaic] {
            let mut project = smart_project(7, false);
            project.layout = layout;
            project.keep_photo_aspect = true;
            project.relayout();
            let original_order = project
                .items
                .iter()
                .map(|item| item.photo.id)
                .collect::<Vec<_>>();
            let original_seed = project.seed;
            let initial_topology = format!("{:?}", project.arrangement);
            assert!(project.arrangement.is_some());
            let mut previous_centers = project
                .items
                .iter()
                .map(|item| (item.x + item.width / 2.0, item.y + item.height / 2.0))
                .collect::<Vec<_>>();
            for step in 0..=80 {
                project.spacing = step as f32 * 0.001;
                project.relayout_spacing();
                assert_eq!(project.seed, original_seed);
                assert_eq!(format!("{:?}", project.arrangement), initial_topology);
                assert_eq!(
                    project
                        .items
                        .iter()
                        .map(|item| item.photo.id)
                        .collect::<Vec<_>>(),
                    original_order
                );
                assert!(
                    inside(&project),
                    "out-of-bounds at spacing={}",
                    project.spacing
                );
                for (item, (last_x, last_y)) in project.items.iter().zip(&previous_centers) {
                    let cx = item.x + item.width / 2.0;
                    let cy = item.y + item.height / 2.0;
                    assert!(
                        (cx - last_x).abs() < 0.025 && (cy - last_y).abs() < 0.025,
                        "unexpected jump layout={layout:?} step={step}, photo={}",
                        item.photo.id
                    );
                }
                previous_centers = project
                    .items
                    .iter()
                    .map(|item| (item.x + item.width / 2.0, item.y + item.height / 2.0))
                    .collect();
            }
            // Explicit Shuffle remains the action that can choose a new
            // composition; the saved optimisation cache is then replaced.
            project.shuffle();
            assert_ne!(format!("{:?}", project.arrangement), initial_topology);
        }
    }

    /// Every layout's geometry for a seed, as one hash of the exact f32 bits.
    fn layout_fingerprint(project: &CollageProject) -> u64 {
        // FNV-1a: stable across Rust releases, unlike DefaultHasher.
        let mut hash: u64 = 0xcbf29ce484222325;
        for item in &project.items {
            for word in [
                item.photo.id as u64,
                item.x.to_bits() as u64,
                item.y.to_bits() as u64,
                item.width.to_bits() as u64,
                item.height.to_bits() as u64,
                item.z as u64,
            ] {
                for byte in word.to_le_bytes() {
                    hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
                }
            }
        }
        hash
    }

    #[test]
    fn the_same_seed_gives_the_same_layout_in_every_layout_kind() {
        // Recorded from the search as it was before candidate 73; a faster
        // search or a new arrangement model must not change one bit.
        let cases = [
            (LayoutKind::Grid, true, 7, 42),
            (LayoutKind::Mosaic, false, 7, 42),
            (LayoutKind::Mosaic, false, 12, 9),
            (LayoutKind::Mosaic, true, 7, 42),
            (LayoutKind::Mosaic, true, 12, 9),
            (LayoutKind::SmartMosaic, true, 3, 42),
            (LayoutKind::SmartMosaic, true, 9, 42),
            (LayoutKind::SmartMosaic, false, 12, 9),
            (LayoutKind::SmartMosaic, true, 24, 1),
        ];
        let mut found = Vec::new();
        for (layout, keep, count, seed) in cases {
            let mut project = smart_project(count, false);
            project.layout = layout;
            project.keep_photo_aspect = keep;
            project.seed = seed;
            project.items[0].photo.visual_weight = 0.9;
            project.relayout();
            found.push(layout_fingerprint(&project));
        }
        let expected: [u64; 9] = [
            1816743993798178503,
            3836111194300517204,
            13664182649724753174,
            16506378975371989043,
            121889388879534214,
            10330088579705403706,
            10023059882029678965,
            998204560762683971,
            16928127197954003614,
        ];
        assert_eq!(found, expected, "{found:?}");
    }

    fn centres(project: &CollageProject) -> Vec<(i64, f32, f32)> {
        let mut centres = project
            .items
            .iter()
            .map(|i| (i.photo.id, i.x + i.width / 2.0, i.y + i.height / 2.0))
            .collect::<Vec<_>>();
        centres.sort_by_key(|c| c.0);
        centres
    }

    fn assert_same_places(before: &[(i64, f32, f32)], after: &[(i64, f32, f32)], what: &str) {
        for (b, a) in before.iter().zip(after) {
            assert_eq!(b.0, a.0);
            assert!(
                (b.1 - a.1).abs() < 0.02 && (b.2 - a.2).abs() < 0.02,
                "{what}: photo {} moved from ({:.3},{:.3}) to ({:.3},{:.3})",
                b.0,
                b.1,
                b.2,
                a.1,
                a.2
            );
        }
    }

    const EVERY_LAYOUT: [(LayoutKind, bool); 4] = [
        (LayoutKind::Grid, true),
        (LayoutKind::Mosaic, false),
        (LayoutKind::Mosaic, true),
        (LayoutKind::SmartMosaic, true),
    ];

    #[test]
    fn a_dragged_swap_survives_a_spacing_change_in_every_layout() {
        for (layout, keep) in EVERY_LAYOUT {
            let mut project = smart_project(7, false);
            project.layout = layout;
            project.keep_photo_aspect = keep;
            project.relayout();
            project.swap_item_positions(0, 5);
            let swapped = centres(&project);
            project.spacing += 0.004;
            project.relayout_spacing();
            assert_same_places(
                &swapped,
                &centres(&project),
                &format!("{layout:?} keep={keep}"),
            );
        }
    }

    #[test]
    fn a_restored_draft_keeps_its_arrangement_when_spacing_changes() {
        for (layout, keep) in EVERY_LAYOUT {
            let mut saved = smart_project(7, false);
            saved.layout = layout;
            saved.keep_photo_aspect = keep;
            saved.relayout();
            saved.swap_item_positions(1, 4);
            let draft = saved.to_draft();
            let photos = saved
                .items
                .iter()
                .map(|item| item.photo.clone())
                .collect::<Vec<_>>();
            let mut restored = smart_project(7, false);
            restored.seed = 7;
            restored.relayout();
            restored.restore(&draft, |id| photos.iter().find(|p| p.id == id).cloned());
            let before = centres(&restored);
            assert_same_places(&centres(&saved), &before, "restore");
            restored.spacing += 0.004;
            restored.relayout_spacing();
            assert_same_places(
                &before,
                &centres(&restored),
                &format!("{layout:?} keep={keep}"),
            );
        }
    }

    #[test]
    fn a_draft_that_lost_a_photo_opens_without_a_hole() {
        let mut saved = smart_project(7, false);
        saved.relayout();
        let draft = saved.to_draft();
        let photos = saved
            .items
            .iter()
            .filter(|item| item.photo.id != 3)
            .map(|item| item.photo.clone())
            .collect::<Vec<_>>();
        let mut restored = smart_project(0, false);
        restored.restore(&draft, |id| photos.iter().find(|p| p.id == id).cloned());
        assert_eq!(restored.items.len(), 6);
        // The six tiles cover the canvas as a fresh layout would, with no
        // empty slot where photo 3 was.
        let mut fresh = restored.clone();
        fresh.relayout();
        assert_eq!(layout_fingerprint(&restored), layout_fingerprint(&fresh));
    }

    #[test]
    fn a_damaged_draft_restores_inside_the_controls_ranges() {
        let mut saved = smart_project(4, false);
        saved.relayout();
        let mut draft = saved.to_draft();
        draft.spacing = 3.0;
        draft.corner_radius = -1.0;
        draft.custom_aspect = 0.0;
        draft.border_width = 9.0;
        draft.border_gap = 5.0;
        let photos = saved
            .items
            .iter()
            .map(|item| item.photo.clone())
            .collect::<Vec<_>>();
        let mut restored = smart_project(0, false);
        restored.restore(&draft, |id| photos.iter().find(|p| p.id == id).cloned());
        assert_eq!(restored.spacing, 0.08);
        assert_eq!(restored.corner_radius, 0.0);
        assert!(!restored.round_corners);
        assert!(restored.custom_aspect >= 0.01);
        assert_eq!(restored.border_width, 0.04);
        assert_eq!(restored.border_gap, crate::collage::model::MAX_BORDER_GAP);
    }

    #[test]
    fn spacing_without_an_arrangement_solves_the_layout_the_user_chose() {
        // A draft that lost a photo has no arrangement; Spacing then solves
        // afresh, and Mosaic/Fit must stay neutral about the hero photo.
        let mut project = smart_project(7, false);
        project.layout = LayoutKind::Mosaic;
        project.keep_photo_aspect = true;
        project.items[3].photo.visual_weight = 1.0;
        project.relayout();
        let fresh = layout_fingerprint(&project);
        project.arrangement = None;
        project.relayout_spacing();
        assert_eq!(layout_fingerprint(&project), fresh);
    }

    #[test]
    fn photos_turned_in_their_tiles_count_with_their_turned_shape() {
        let mut project = project(6, LayoutKind::SmartMosaic, 3);
        for item in &mut project.items {
            item.photo.aspect_ratio = 0.66;
        }
        project.choose_smart_canvas();
        assert!(project.effective_aspect_ratio() < 1.0);
        for item in &mut project.items {
            item.rotation = 90.0;
        }
        project.choose_smart_canvas();
        assert!(project.effective_aspect_ratio() > 1.0);
        // A full solve keeps the turn: it is the user's, not the layout's.
        project.relayout();
        assert!(project.items.iter().all(|item| item.rotation == 90.0));
    }

    #[test]
    fn smart_mosaic_allows_limited_crop_when_no_crop_is_disabled() {
        let mut project = smart_project(8, false);
        project.keep_photo_aspect = false;
        project.relayout();
        assert_valid_smart_layout(&project);
        let worst = project
            .items
            .iter()
            .map(|item| {
                let tile = item.width * project.effective_aspect_ratio() / item.height.max(0.001);
                (tile / item.photo.aspect_ratio).ln().abs()
            })
            .fold(0.0, f32::max);
        assert!(worst < 1.75, "severe crop selected: {worst}");
    }
}
