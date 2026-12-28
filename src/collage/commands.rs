//! Collage commands (candidate 75): every user action on the collage as one
//! command that changes the project once and says once what the preview must
//! redo. The GTK adapter (`editor.rs`) turns widget signals into commands,
//! applies the effect, and re-syncs its controls from the project with their
//! handlers muted, so one action is one solve however many controls move
//! (Reset used to cascade into several). Undo and Redo restore whole project
//! snapshots (`CollageHistory`); a slider drag is one step.
use std::time::{Duration, Instant};

use super::model::{
    AspectRatio, Background, CollageOrientation, CollageProject, LayoutKind, PhotoBorder,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CollageCommand {
    SetLayout(LayoutKind),
    /// Fit (true) or Fill.
    SetFit(bool),
    SetOrientation(CollageOrientation),
    SetAspect(AspectRatio),
    /// The custom width:height while it is typed or spun: the arrangement is
    /// kept and only resized, like Spacing.
    SetCustomAspect(f32),
    /// A pause after the custom ratio: solve once for the new canvas.
    SettleCustomAspect,
    SetBackground(Background),
    SetCornerRadius(f32),
    SetSpacing(f32),
    SetBorder(PhotoBorder),
    SetBorderWidth(f32),
    SetBorderGap(f32),
    SetBorderOpacity(f32),
    /// Two photos exchange places (by item index).
    Swap(usize, usize),
    /// Turn a photo in its tile by quarter turns (+1 clockwise).
    Rotate(usize, i32),
    Remove(usize),
    Shuffle,
    Reset,
}

/// What the preview must redo after a command, cheapest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Effect {
    None,
    /// Canvas and letterbox colour only.
    Background,
    /// Tile positions, sizes, corners, outline, rotation.
    Geometry,
    /// The tiles themselves may change: reuse them if the photos are the
    /// same, else rebuild.
    Tiles,
}

/// Sliders and the custom ratio arrive as many small commands; those of one
/// kind within this pause are one Undo step.
const BURST: Duration = Duration::from_millis(1000);
const HISTORY_LIMIT: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Burst {
    CustomAspect,
    CornerRadius,
    Spacing,
    BorderWidth,
    BorderGap,
    BorderOpacity,
}

impl CollageCommand {
    fn burst(self) -> Option<Burst> {
        match self {
            CollageCommand::SetCustomAspect(_) | CollageCommand::SettleCustomAspect => {
                Some(Burst::CustomAspect)
            }
            CollageCommand::SetCornerRadius(_) => Some(Burst::CornerRadius),
            CollageCommand::SetSpacing(_) => Some(Burst::Spacing),
            CollageCommand::SetBorderWidth(_) => Some(Burst::BorderWidth),
            CollageCommand::SetBorderGap(_) => Some(Burst::BorderGap),
            CollageCommand::SetBorderOpacity(_) => Some(Burst::BorderOpacity),
            _ => None,
        }
    }
}

/// The collage's Undo history: whole-project snapshots, a burst of one
/// slider kind being one step. The editor's project is passed in.
#[derive(Default)]
pub(super) struct CollageHistory {
    past: Vec<CollageProject>,
    future: Vec<CollageProject>,
    burst: Option<(Burst, Instant)>,
}

impl CollageHistory {
    pub(super) fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Record `project` as it is now as one Undo step, before a change made
    /// outside the commands (Add Photos).
    pub(super) fn checkpoint(&mut self, project: &CollageProject) {
        self.burst = None;
        self.push_past(project.clone());
    }

    /// Every stored state, to keep photo metadata current in all of them.
    pub(super) fn snapshots_mut(&mut self) -> impl Iterator<Item = &mut CollageProject> {
        self.past.iter_mut().chain(self.future.iter_mut())
    }

    fn push_past(&mut self, snapshot: CollageProject) {
        self.past.push(snapshot);
        if self.past.len() > HISTORY_LIMIT {
            self.past.remove(0);
        }
        self.future.clear();
    }

    pub(super) fn run(
        &mut self,
        project: &mut CollageProject,
        command: CollageCommand,
        now: Instant,
    ) -> Effect {
        let before = project.clone();
        let effect = apply(project, command);
        if effect == Effect::None {
            return effect;
        }
        // One step per burst: the first command of a burst records the
        // state before it; the rest (and the settle) join it.
        let joins = match (command.burst(), self.burst) {
            (Some(kind), Some((open, at))) => kind == open && now.duration_since(at) <= BURST,
            _ => false,
        };
        if command != CollageCommand::SettleCustomAspect && !joins {
            self.push_past(before);
        }
        self.burst = command.burst().map(|kind| (kind, now));
        effect
    }

    pub(super) fn undo(&mut self, project: &mut CollageProject) -> Option<Effect> {
        let previous = self.past.pop()?;
        self.future.push(std::mem::replace(project, previous));
        self.burst = None;
        Some(Effect::Tiles)
    }

    pub(super) fn redo(&mut self, project: &mut CollageProject) -> Option<Effect> {
        let next = self.future.pop()?;
        self.past.push(std::mem::replace(project, next));
        self.burst = None;
        Some(Effect::Tiles)
    }
}

/// The photo whose tile holds the point (canvas fractions 0..1) when
/// `dragged` is dropped there; never the dragged photo itself.
pub(super) fn drop_target(
    project: &CollageProject,
    dragged: usize,
    x: f64,
    y: f64,
) -> Option<usize> {
    project
        .items
        .iter()
        .enumerate()
        .rev()
        .find(|(candidate, item)| {
            *candidate != dragged
                && x >= item.x as f64
                && x <= (item.x + item.width) as f64
                && y >= item.y as f64
                && y <= (item.y + item.height) as f64
        })
        .map(|(candidate, _)| candidate)
}

/// Change the project for one command. `Effect::None` means nothing changed.
fn apply(project: &mut CollageProject, command: CollageCommand) -> Effect {
    use CollageCommand::*;
    let packed =
        |p: &CollageProject| matches!(p.layout, LayoutKind::Mosaic | LayoutKind::SmartMosaic);
    match command {
        SetLayout(layout) => {
            if project.layout == layout {
                return Effect::None;
            }
            project.layout = layout;
            project.relayout();
            Effect::Tiles
        }
        SetFit(fit) => {
            if project.keep_photo_aspect == fit {
                return Effect::None;
            }
            project.keep_photo_aspect = fit;
            if packed(project) {
                project.relayout();
                Effect::Tiles
            } else {
                // Grid always fills; the choice waits for a packed layout.
                Effect::Geometry
            }
        }
        SetOrientation(orientation) => {
            if project.orientation == orientation {
                return Effect::None;
            }
            project.orientation = orientation;
            project.relayout();
            Effect::Tiles
        }
        SetAspect(aspect) => {
            if project.aspect == aspect {
                return Effect::None;
            }
            project.aspect = aspect;
            project.relayout();
            Effect::Tiles
        }
        SetCustomAspect(ratio) => {
            let ratio = ratio.max(0.01);
            if (project.custom_aspect - ratio).abs() < f32::EPSILON {
                return Effect::None;
            }
            project.custom_aspect = ratio;
            if project.aspect != AspectRatio::Custom {
                return Effect::Geometry;
            }
            project.relayout_spacing();
            Effect::Geometry
        }
        SettleCustomAspect => {
            if project.aspect != AspectRatio::Custom {
                return Effect::None;
            }
            project.relayout();
            Effect::Tiles
        }
        SetBackground(background) => {
            if project.background == background {
                return Effect::None;
            }
            project.background = background;
            Effect::Background
        }
        SetCornerRadius(radius) => {
            let radius = radius.clamp(0.0, 0.5);
            if project.corner_radius == radius && project.round_corners == (radius > 0.0) {
                return Effect::None;
            }
            project.corner_radius = radius;
            project.round_corners = radius > 0.0;
            Effect::Geometry
        }
        SetSpacing(spacing) => {
            if project.spacing == spacing {
                return Effect::None;
            }
            project.spacing = spacing;
            project.relayout_spacing();
            Effect::Geometry
        }
        SetBorder(border) => {
            if project.border == border {
                return Effect::None;
            }
            project.border = border;
            Effect::Geometry
        }
        SetBorderWidth(width) => {
            let width = width.clamp(
                crate::collage::model::MIN_BORDER_WIDTH,
                crate::collage::model::MAX_BORDER_WIDTH,
            );
            if project.border_width == width {
                return Effect::None;
            }
            project.border_width = width;
            Effect::Geometry
        }
        SetBorderGap(gap) => {
            let gap = gap.clamp(0.0, crate::collage::model::MAX_BORDER_GAP);
            if project.border_gap == gap {
                return Effect::None;
            }
            project.border_gap = gap;
            Effect::Geometry
        }
        SetBorderOpacity(opacity) => {
            let opacity = opacity.clamp(crate::collage::model::MIN_BORDER_OPACITY, 1.0);
            if project.border_opacity == opacity {
                return Effect::None;
            }
            project.border_opacity = opacity;
            Effect::Geometry
        }
        Swap(first, second) => {
            let count = project.items.len();
            if first == second || first >= count || second >= count {
                return Effect::None;
            }
            project.swap_item_positions(first, second);
            Effect::Geometry
        }
        Rotate(index, turns) => {
            let Some(item) = project.items.get_mut(index) else {
                return Effect::None;
            };
            if turns.rem_euclid(4) == 0 {
                return Effect::None;
            }
            item.rotation = (item.rotation + 90.0 * turns as f32).rem_euclid(360.0);
            Effect::Geometry
        }
        Remove(index) => {
            if index >= project.items.len() {
                return Effect::None;
            }
            project.items.remove(index);
            project.relayout();
            Effect::Tiles
        }
        Shuffle => {
            if project.items.len() < 2 {
                return Effect::None;
            }
            project.shuffle();
            Effect::Tiles
        }
        Reset => {
            project.layout = LayoutKind::SmartMosaic;
            project.custom_aspect = 16.0 / 9.0;
            project.background = Background::White;
            project.border = PhotoBorder::None;
            project.border_width = crate::collage::model::MIN_BORDER_WIDTH;
            project.border_gap = 0.0;
            project.border_opacity = 1.0;
            project.round_corners = false;
            project.corner_radius = 0.0;
            project.spacing = 0.018;
            project.keep_photo_aspect = true;
            for item in &mut project.items {
                item.rotation = 0.0;
            }
            // Reset restores Smart AI itself, including its canvas
            // recommendation for the current photo selection.
            project.choose_smart_canvas();
            project.relayout();
            Effect::Tiles
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collage::model::{CollageItem, CollagePhoto};
    use CollageCommand::*;

    struct Session {
        project: CollageProject,
        history: CollageHistory,
    }

    impl Session {
        fn run(&mut self, command: CollageCommand, now: Instant) -> Effect {
            self.history.run(&mut self.project, command, now)
        }
        fn undo(&mut self) -> Option<Effect> {
            self.history.undo(&mut self.project)
        }
        fn redo(&mut self) -> Option<Effect> {
            self.history.redo(&mut self.project)
        }
        fn can_undo(&self) -> bool {
            self.history.can_undo()
        }
        fn can_redo(&self) -> bool {
            self.history.can_redo()
        }
    }

    fn session(count: usize) -> Session {
        let mut project = CollageProject::new(Vec::new());
        let aspects = [0.66, 1.5, 1.33, 0.75, 1.78, 1.0, 0.56];
        project.items = (0..count)
            .map(|i| CollageItem {
                photo: CollagePhoto {
                    id: i as i64,
                    folder_id: None,
                    path: String::new(),
                    filename: String::new(),
                    thumbnail_path: None,
                    mtime: 0,
                    size_bytes: 0,
                    library_rotation: 0,
                    edit_recipe: String::new(),
                    aspect_ratio: aspects[i % aspects.len()],
                    visual_weight: 0.5,
                    source_long_edge: 0,
                },
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                rotation: 0.0,
                z: i,
            })
            .collect();
        project.relayout();
        Session {
            project,
            history: CollageHistory::default(),
        }
    }

    fn places(project: &CollageProject) -> Vec<(i64, u32, u32, u32, u32)> {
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
            .collect()
    }

    #[test]
    fn each_action_says_the_least_the_preview_must_redo() {
        let now = Instant::now();
        let mut s = session(5);
        assert_eq!(
            s.run(SetBackground(Background::Black), now),
            Effect::Background
        );
        assert_eq!(s.run(SetSpacing(0.03), now), Effect::Geometry);
        assert_eq!(s.run(SetCornerRadius(0.2), now), Effect::Geometry);
        assert_eq!(s.run(SetBorder(PhotoBorder::Grey), now), Effect::Geometry);
        assert_eq!(s.run(Rotate(1, 1), now), Effect::Geometry);
        assert_eq!(s.run(Swap(0, 2), now), Effect::Geometry);
        assert_eq!(s.run(SetLayout(LayoutKind::Grid), now), Effect::Tiles);
        assert_eq!(s.run(SetLayout(LayoutKind::Grid), now), Effect::None);
        // Fit has nothing to do under Grid until a packed layout returns.
        assert_eq!(s.run(SetFit(false), now), Effect::Geometry);
        assert_eq!(s.run(Remove(9), now), Effect::None);
        assert_eq!(s.run(Remove(4), now), Effect::Tiles);
        assert_eq!(s.project.items.len(), 4);
    }

    #[test]
    fn a_drop_lands_on_the_tile_under_the_pointer_never_on_itself() {
        let mut s = session(4);
        s.run(SetLayout(LayoutKind::Grid), Instant::now());
        // 2x2 grid: item 3 is bottom right.
        let p = &s.project;
        assert_eq!(drop_target(p, 0, 0.75, 0.75), Some(3));
        assert_eq!(drop_target(p, 0, 0.25, 0.25), None);
        assert_eq!(drop_target(p, 0, 0.5, 0.0005), None);
        assert_eq!(drop_target(p, 0, 1.5, 0.5), None);
    }

    #[test]
    fn reset_is_one_solve_and_one_undo_step() {
        let now = Instant::now();
        let mut s = session(6);
        s.run(SetLayout(LayoutKind::Grid), now);
        s.run(SetBorder(PhotoBorder::Black), now);
        s.run(Rotate(2, 1), now);
        let before_reset = places(&s.project);
        assert_eq!(s.run(Reset, now), Effect::Tiles);
        assert_eq!(s.project.layout, LayoutKind::SmartMosaic);
        assert_eq!(s.project.border, PhotoBorder::None);
        assert!(s.project.items.iter().all(|i| i.rotation == 0.0));
        s.undo();
        assert_eq!(places(&s.project), before_reset);
        assert_eq!(s.project.border, PhotoBorder::Black);
    }

    #[test]
    fn a_slider_drag_is_one_undo_step() {
        let start = Instant::now();
        let mut s = session(5);
        let original = s.project.spacing;
        for step in 0..20 {
            let at = start + Duration::from_millis(step * 30);
            s.run(SetSpacing(0.02 + step as f32 * 0.001), at);
        }
        assert_eq!(s.undo(), Some(Effect::Tiles));
        assert_eq!(s.project.spacing, original);
        assert!(!s.can_undo());
        // A later drag after a pause is a step of its own.
        s.redo();
        s.run(SetSpacing(0.05), start + Duration::from_secs(5));
        s.undo();
        assert!((s.project.spacing - 0.039).abs() < 1e-6);
    }

    #[test]
    fn custom_ratio_resizes_while_typed_and_solves_once_after_a_pause() {
        let now = Instant::now();
        let mut s = session(6);
        s.run(SetAspect(AspectRatio::Custom), now);
        let order = |p: &CollageProject| p.items.iter().map(|i| i.photo.id).collect::<Vec<_>>();
        let arrangement = s.project.arrangement.clone();
        assert_eq!(s.run(SetCustomAspect(2.0), now), Effect::Geometry);
        assert_eq!(s.run(SetCustomAspect(2.2), now), Effect::Geometry);
        // Still the same arrangement, only resized.
        assert_eq!(s.project.arrangement, arrangement);
        let before = order(&s.project);
        assert_eq!(s.run(SettleCustomAspect, now), Effect::Tiles);
        assert_eq!(order(&s.project), before);
        // Typing and the settle are one step back to the preset canvas.
        s.undo();
        assert_eq!(s.project.custom_aspect, 16.0 / 9.0);
    }

    #[test]
    fn undo_and_redo_walk_the_history_and_a_new_action_drops_redo() {
        let now = Instant::now();
        let mut s = session(5);
        let start = places(&s.project);
        s.run(Shuffle, now);
        let shuffled = places(&s.project);
        assert_ne!(shuffled, start);
        s.run(SetBackground(Background::Black), now);
        s.undo();
        s.undo();
        assert_eq!(places(&s.project), start);
        assert!(!s.can_undo() && s.can_redo());
        s.redo();
        assert_eq!(places(&s.project), shuffled);
        s.run(SetBorder(PhotoBorder::White), now);
        assert!(!s.can_redo());
        assert_eq!(s.undo(), Some(Effect::Tiles));
        assert_eq!(s.project.border, PhotoBorder::None);
    }
}
