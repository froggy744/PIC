//! **Compare session** (candidate 38, Compare Mode Stage 2): pure, no GTK.
//!
//! Two panes side by side: a pinned **reference** and the current
//! **candidate**, picked from the gallery selection. The session decides
//! which photo each pane shows, which pane is active (Properties, InfoBar and
//! marks follow it), whether zoom and pan are synchronised, and when an
//! asynchronous result is stale.
//!
//! Staleness: every open gets a new [`CompareSessionId`], and each pane has
//! its own generation that moves only when that pane's photo (or its pixels)
//! changes. A result carries a [`PaneTicket`] and is shown only while
//! [`CompareSession::is_current`] says so, so changing the candidate never
//! invalidates the reference, and nothing from a closed or earlier session
//! is ever shown.
//!
//! The GTK adapter (`compare_widgets.rs`) is the only owner of a
//! `CompareSession`.

use std::sync::atomic::{AtomicU64, Ordering};

/// A photo's catalog id.
pub(super) type PhotoId = i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Reference,
    Candidate,
}

impl Pane {
    fn slot(self) -> usize {
        match self {
            Pane::Reference => 0,
            Pane::Candidate => 1,
        }
    }
}

/// A screen side of Compare. Which pane each side shows is the session's
/// decision ([`CompareSession::pane_at`]): the reference starts on the left,
/// and pinning the right side makes its photo the reference where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

impl Side {
    /// 0 for the left side, 1 for the right.
    pub(super) fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }
}

/// Which version of its photo a side shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Version {
    /// As the library shows it: two photos side by side.
    Saved,
    /// Original beside edited: the photo without its look, on the left.
    Original,
    /// Original beside edited: the photo with its edit, on the right.
    Edited,
}

/// What one side of Compare shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SideLayout {
    pub(super) pane: Pane,
    pub(super) photo: PhotoId,
    /// "Reference" or "Candidate" while a side is pinned, "Original" or
    /// "Edited" while one photo is shown both ways; empty for pairs.
    pub(super) role: &'static str,
    /// This side's pin is on (it shows the pinned reference).
    pub(super) pinned: bool,
    /// False while the other side is shown alone.
    pub(super) visible: bool,
}

/// **Compare layout**: everything Compare's chrome shows, decided by the
/// session, so the GTK adapter only draws it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CompareLayout {
    /// Left, then right.
    pub(super) sides: [SideLayout; 2],
    /// The side showing the active (current) pane.
    pub(super) active: Side,
    /// "1 and 2 of 5", "2 of 4" or, one pane alone,
    /// "3 of 5".
    pub(super) position: String,
    /// A side is pinned (the Compare toggle is on).
    pub(super) pinned: bool,
    /// Both sides show one photo, original beside edited.
    pub(super) original: bool,
}

/// One open of Compare; never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CompareSessionId(u64);

impl CompareSessionId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Names the pane content an asynchronous request was started for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PaneTicket {
    session: CompareSessionId,
    pane: Pane,
    generation: u64,
}

/// The zoom of a pane, in terms that mean the same in two photos of
/// different sizes (like the normalised centre of [`PaneView`]), so a
/// synced pane visibly follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Zoom {
    Fit,
    /// True 100%: one image pixel per screen pixel, in both photos.
    OneToOne,
    /// A manual zoom (slider, Ctrl+wheel, keys) as a multiple of the pane's
    /// Fit: 2.0 shows the photo twice its Fit size.
    Scale(f64),
}

impl Zoom {
    /// The zoom a viewer shows at `native` scale (1.0 is 100%, 0 is Fit)
    /// when its photo fits at `fit` scale. With no layout yet (`fit` 0) the
    /// native value is kept as it is.
    pub(super) fn from_native(native: f64, fit: f64) -> Self {
        if native <= 0.0 {
            Zoom::Fit
        } else if fit > 0.0 {
            Zoom::Scale(native / fit)
        } else {
            Zoom::Scale(native)
        }
    }

    /// The native scale (0 is Fit) to give a viewer whose photo fits at
    /// `fit` scale; `None` for 1:1, which has its own path.
    pub(super) fn native(self, fit: f64) -> Option<f64> {
        match self {
            Zoom::Fit => Some(0.0),
            Zoom::OneToOne => None,
            Zoom::Scale(times_fit) if fit > 0.0 => Some(times_fit * fit),
            Zoom::Scale(native) => Some(native),
        }
    }
}

/// What a pane shows of its photo: the zoom and the image point at the
/// viewport centre, normalised to 0..1 on each axis so it means the same
/// place in two photos of different sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PaneView {
    pub(super) zoom: Zoom,
    pub(super) center: (f64, f64),
}

impl PaneView {
    pub(super) const FIT: Self = Self {
        zoom: Zoom::Fit,
        center: (0.5, 0.5),
    };
}

/// What a pane reported about its own view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewReport {
    /// Its zoom or 1:1 changed (Ctrl+wheel, keys, double-click, a load).
    Zoomed,
    /// It panned.
    Panned,
}

/// What the adapter must do to another pane after a view change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ViewCommand {
    /// Zoom `pane` to `zoom` around the pointer position on screen the
    /// reporting pane zoomed at, so both show the same spot.
    ZoomAtPointer { pane: Pane, zoom: Zoom },
    /// Move `pane` to `view`. A zoom lays the picture out first: centre it
    /// again once it has, while `ticket` is still current.
    Apply {
        pane: Pane,
        view: PaneView,
        ticket: PaneTicket,
    },
}

/// Where Escape returns to: the gallery selection and scroll as they were
/// when Compare opened. Plain values; the adapter reads and restores them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GalleryReturn {
    pub(super) selection: Vec<PhotoId>,
    pub(super) anchor: Option<PhotoId>,
    pub(super) scroll: f64,
}

/// Which panes must load their photo again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Reload {
    pub(super) reference: bool,
    pub(super) candidate: bool,
}

impl Reload {
    const NONE: Self = Self {
        reference: false,
        candidate: false,
    };
    const BOTH: Self = Self {
        reference: true,
        candidate: true,
    };
    const CANDIDATE: Self = Self {
        reference: false,
        candidate: true,
    };

    fn pane(pane: Pane) -> Self {
        match pane {
            Pane::Reference => Self {
                reference: true,
                candidate: false,
            },
            Pane::Candidate => Self::CANDIDATE,
        }
    }
}

/// What a photo removal did to the session.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Removal {
    /// The photo was not in Compare.
    Unchanged,
    Reload(Reload),
    /// Fewer than two photos are left: Compare closed. Return to the gallery
    /// (the removed photo is no longer in the selection).
    Closed(GalleryReturn),
}

/// What Escape (or mouse Back) does in Compare: one layer at a time.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Back {
    /// These panes were zoomed: they go back to Fit; Compare stays open.
    Fit(Vec<Pane>),
    /// One photo was shown alone: side by side comes back (load `Reload`).
    Pair(Reload),
    /// Nothing left to step back from: close Compare.
    Close,
}

/// Why Compare did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OpenRefused {
    /// Fewer than two distinct photos to compare.
    TooFewPhotos,
    /// Compare is already open.
    AlreadyOpen,
}

/// One photo on both sides, original beside edited, and the pair's own state
/// to come back to. The pair's photos, pin and sides stay as they are in
/// [`Open`].
#[derive(Clone, Debug)]
struct BesideOriginal {
    photo: PhotoId,
    active: Pane,
    views: [PaneView; 2],
    solo: Option<Pane>,
}

#[derive(Debug)]
struct Open {
    id: CompareSessionId,
    reference: PhotoId,
    /// The other selected photos, in gallery order.
    candidates: Vec<PhotoId>,
    position: usize,
    active: Pane,
    /// Per pane (reference, candidate). Synced (kept equal) while a side is
    /// pinned or `sync_unpinned` is on; else each pane's own.
    views: [PaneView; 2],
    /// The Sync toggle: zoom and pan sync while browsing pairs too.
    sync_unpinned: bool,
    /// One pane shown alone (double-click); steps move it one photo at a
    /// time.
    solo: Option<Pane>,
    /// The hidden pane's photo changed while one pane was shown alone: it
    /// loads when side by side comes back.
    hidden_stale: bool,
    generations: [u64; 2],
    /// Per pane: the load started for its photo whose first decode is not
    /// on screen yet. The session's view for the pane waits for it.
    loading: [Option<u64>; 2],
    return_to: GalleryReturn,
    /// Every photo Compare browses, in gallery order.
    photos: Vec<PhotoId>,
    /// Opened from the viewer: the gallery selects the photo the viewer
    /// comes back on.
    from_viewer: bool,
    /// No pane pinned: a step moves both panes to the next pair.
    paired: bool,
    /// Just unpinned: the next pair continues from this, the photo that was
    /// browsed, not from the pinned one.
    resume_from: Option<PhotoId>,
    /// The reference is on the right side: the right side was pinned. The
    /// photos stay where they are; a new pair starts on the left again.
    flipped: bool,
    /// The active photo is shown original beside edited, not the pair.
    original: Option<BesideOriginal>,
}

impl Open {
    fn pane_at(&self, side: Side) -> Pane {
        if side.index() ^ usize::from(self.flipped) == 0 {
            Pane::Reference
        } else {
            Pane::Candidate
        }
    }

    fn side_of(&self, pane: Pane) -> Side {
        if pane.slot() ^ usize::from(self.flipped) == 0 {
            Side::Left
        } else {
            Side::Right
        }
    }

    fn photo(&self, pane: Pane) -> PhotoId {
        match (&self.original, pane) {
            (Some(original), _) => original.photo,
            (None, Pane::Reference) => self.reference,
            (None, Pane::Candidate) => self.candidate(),
        }
    }

    fn version(&self, pane: Pane) -> Version {
        match (&self.original, self.side_of(pane)) {
            (None, _) => Version::Saved,
            (Some(_), Side::Left) => Version::Original,
            (Some(_), Side::Right) => Version::Edited,
        }
    }

    /// Show the active photo original beside edited, at the active pane's
    /// place in the photo.
    fn show_original(&mut self) -> Reload {
        self.original = Some(BesideOriginal {
            photo: self.photo(self.active),
            active: self.active,
            views: self.views,
            solo: self.solo.take(),
        });
        self.views = [self.views[self.active.slot()]; 2];
        self.bump(Reload::BOTH)
    }

    /// Back to the pair as it was. The caller loads the panes.
    fn restore_pair(&mut self) {
        if let Some(original) = self.original.take() {
            self.active = original.active;
            self.views = original.views;
            self.solo = original.solo;
        }
    }

    fn hide_original(&mut self) -> Reload {
        self.restore_pair();
        self.bump(Reload::BOTH);
        match self.solo {
            Some(solo) => {
                self.hidden_stale = true;
                Reload::pane(solo)
            }
            None => Reload::BOTH,
        }
    }

    /// Original beside edited: the previous or next photo, both ways.
    fn step_original(&mut self, direction: i32) -> Reload {
        let Some(shown) = self.original.as_ref().map(|original| original.photo) else {
            return Reload::NONE;
        };
        let last = self.photos.len() - 1;
        let index = self.index(shown);
        let target = index
            .saturating_add_signed(direction.signum() as isize)
            .min(last);
        if target == index {
            return Reload::NONE;
        }
        self.show_original_of(self.photos[target])
    }

    fn show_original_of(&mut self, photo: PhotoId) -> Reload {
        if let Some(original) = self.original.as_mut() {
            original.photo = photo;
        }
        self.views = [PaneView::FIT; 2];
        self.bump(Reload::BOTH)
    }

    /// Side by side: show `photo` on the unpinned side, or on the active one
    /// while nothing is pinned, and make it active. The other side keeps its
    /// photo and both stay where they are. A photo already shown only
    /// becomes active.
    fn show_beside(&mut self, photo: PhotoId) -> Reload {
        if photo == self.reference || photo == self.candidate() {
            self.active = if photo == self.reference {
                Pane::Reference
            } else {
                Pane::Candidate
            };
            return Reload::NONE;
        }
        if self.paired {
            // A photo from elsewhere opens at Fit; synced, both do.
            if self.sync_unpinned {
                self.views = [PaneView::FIT; 2];
            } else {
                self.views[self.active.slot()] = PaneView::FIT;
            }
            self.resume_from = None;
        } else {
            self.active = Pane::Candidate;
        }
        match self.active {
            Pane::Reference => self.show(photo, self.candidate()),
            Pane::Candidate => self.show(self.reference, photo),
        }
        self.bump(Reload::pane(self.active))
    }

    /// Browsing pairs side by side, a pair always starts on the left: when
    /// `reload` changes the pair while the reference is on the right, the
    /// reference moves back to the left, so both sides reload.
    fn pair_on_the_left(&mut self, reload: Reload) -> Reload {
        if self.paired
            && self.solo.is_none()
            && reload != Reload::NONE
            && std::mem::take(&mut self.flipped)
        {
            Reload::BOTH
        } else {
            reload
        }
    }

    fn synced(&self) -> bool {
        !self.paired || self.sync_unpinned || self.original.is_some()
    }

    fn candidate(&self) -> PhotoId {
        self.candidates[self.position]
    }

    /// Show `reference` and `candidate`; the candidates are every other
    /// photo in gallery order.
    fn show(&mut self, reference: PhotoId, candidate: PhotoId) {
        self.reference = reference;
        self.candidates = self
            .photos
            .iter()
            .copied()
            .filter(|&photo| photo != reference)
            .collect();
        self.position = self
            .candidates
            .iter()
            .position(|&photo| photo == candidate)
            .unwrap_or(0);
    }

    fn index(&self, photo: PhotoId) -> usize {
        self.photos.iter().position(|&id| id == photo).unwrap_or(0)
    }

    /// Unpinned step: the pair after the later photo shown, or before the
    /// earlier one; just after unpinning, after or before the photo that was
    /// browsed. An odd end shows the last (or first) two.
    fn step_pair(&mut self, direction: i32) -> Reload {
        let count = self.photos.len();
        let shown = match self.resume_from.take() {
            Some(browsed) => [self.index(browsed); 2],
            None => [self.index(self.reference), self.index(self.candidate())],
        };
        let first = if direction > 0 {
            let later = shown[0].max(shown[1]);
            (later + 1).min(count - 2)
        } else if direction < 0 {
            let earlier = shown[0].min(shown[1]);
            earlier.saturating_sub(2)
        } else {
            return Reload::NONE;
        };
        let (reference, candidate) = (self.photos[first], self.photos[first + 1]);
        let reload = Reload {
            reference: reference != self.reference,
            candidate: candidate != self.candidate(),
        };
        if reload == Reload::NONE {
            return reload;
        }
        self.show(reference, candidate);
        // A new pair opens at Fit, like a photo in the viewer.
        self.views = [PaneView::FIT; 2];
        self.bump(reload)
    }

    /// One pane shown alone: step its photo to the next (or previous) one
    /// among all browsed photos. Pinned, the other side's locked photo is
    /// skipped and kept; unpinned, the hidden pane gets a neighbour so the
    /// pair is ready on the way back. Only `pane` reloads now.
    fn step_solo(&mut self, pane: Pane, direction: i32) -> Reload {
        if direction == 0 {
            return Reload::NONE;
        }
        let current = match pane {
            Pane::Reference => self.reference,
            Pane::Candidate => self.candidate(),
        };
        let locked = (!self.paired).then(|| match pane {
            Pane::Reference => self.candidate(),
            Pane::Candidate => self.reference,
        });
        let count = self.photos.len();
        let mut target = self.index(current);
        loop {
            target = match direction.signum() {
                1 if target + 1 < count => target + 1,
                -1 if target > 0 => target - 1,
                _ => return Reload::NONE,
            };
            if Some(self.photos[target]) != locked {
                break;
            }
        }
        self.show_solo(pane, target)
    }

    /// One pane shown alone: show the browsed photo at `target` in it (never
    /// the locked one). The hidden pane as in [`Open::step_solo`].
    fn show_solo(&mut self, pane: Pane, target: usize) -> Reload {
        let locked = (!self.paired).then(|| match pane {
            Pane::Reference => self.candidate(),
            Pane::Candidate => self.reference,
        });
        let count = self.photos.len();
        let photo = self.photos[target];
        let (reference, candidate) = match (pane, locked) {
            (Pane::Reference, Some(other)) => (photo, other),
            (Pane::Candidate, Some(other)) => (other, photo),
            (Pane::Reference, None) => {
                let next = if target + 1 < count {
                    target + 1
                } else {
                    target - 1
                };
                (photo, self.photos[next])
            }
            (Pane::Candidate, None) => {
                let previous = if target > 0 { target - 1 } else { target + 1 };
                (self.photos[previous], photo)
            }
        };
        let changed = Reload {
            reference: reference != self.reference,
            candidate: candidate != self.candidate(),
        };
        self.show(reference, candidate);
        self.resume_from = None;
        if self.paired {
            self.views = [PaneView::FIT; 2];
        }
        self.bump(changed);
        let hidden_changed = match pane {
            Pane::Reference => changed.candidate,
            Pane::Candidate => changed.reference,
        };
        self.hidden_stale |= hidden_changed;
        Reload::pane(pane)
    }

    fn bump(&mut self, reload: Reload) -> Reload {
        if reload.reference {
            self.generations[0] = self.generations[0].wrapping_add(1);
        }
        if reload.candidate {
            self.generations[1] = self.generations[1].wrapping_add(1);
        }
        reload
    }
}

/// The one owner of Compare's state. Closed by default.
#[derive(Debug, Default)]
pub(super) struct CompareSession {
    open: Option<Open>,
    /// The (left, right) photos when Compare last closed: reopened on one
    /// of them, Compare shows that pair on the same sides. Forgotten on a
    /// library switch (the ids name other photos there).
    last_pair: Option<(PhotoId, PhotoId)>,
}

impl CompareSession {
    /// Open Compare on the gallery `selection` (in gallery order). The
    /// reference is `anchor` when it is selected, else the first photo; the
    /// candidates are the others in gallery order, starting with the first
    /// one after the reference (or the last one before it). Duplicates are
    /// ignored. It opens unpinned (no sync) with both panes at Fit.
    pub(super) fn open(
        &mut self,
        selection: &[PhotoId],
        anchor: Option<PhotoId>,
        scroll: f64,
    ) -> Result<CompareSessionId, OpenRefused> {
        if self.open.is_some() {
            return Err(OpenRefused::AlreadyOpen);
        }
        let mut photos: Vec<PhotoId> = Vec::with_capacity(selection.len());
        for &photo in selection {
            if !photos.contains(&photo) {
                photos.push(photo);
            }
        }
        if photos.len() < 2 {
            return Err(OpenRefused::TooFewPhotos);
        }
        let reference_index = anchor
            .and_then(|anchor| photos.iter().position(|&photo| photo == anchor))
            .unwrap_or(0);
        let reference = photos.remove(reference_index);
        // `photos` now holds the candidates; the one that followed the
        // reference sits at the reference's old index.
        let position = reference_index.min(photos.len() - 1);
        let id = CompareSessionId::next();
        self.open = Some(Open {
            id,
            reference,
            candidates: photos,
            position,
            active: Pane::Reference,
            views: [PaneView::FIT; 2],
            sync_unpinned: false,
            solo: None,
            hidden_stale: false,
            generations: [1, 1],
            loading: [None; 2],
            return_to: GalleryReturn {
                selection: selection.to_vec(),
                anchor,
                scroll,
            },
            from_viewer: false,
            photos: Vec::new(),
            paired: true,
            resume_from: None,
            flipped: false,
            original: None,
        });
        if let Some(open) = self.open.as_mut() {
            let mut photos = open.candidates.clone();
            photos.insert(reference_index, open.reference);
            open.photos = photos;
        }
        if let Some(anchor) = anchor {
            self.resume_last_pair(anchor);
        }
        Ok(id)
    }

    /// Opened on `anchor`, one of the last pair shown: show that pair on the
    /// same sides again, with `anchor` current.
    fn resume_last_pair(&mut self, anchor: PhotoId) {
        let Some((left, right)) = self.last_pair else {
            return;
        };
        if anchor != left && anchor != right {
            return;
        }
        if self.show_pair(left, right) {
            self.set_active(if anchor == right {
                Pane::Candidate
            } else {
                Pane::Reference
            });
        }
    }

    /// What Compare's chrome shows now; `None` while closed.
    pub(super) fn layout(&self) -> Option<CompareLayout> {
        let open = self.open.as_ref()?;
        let side = |side: Side| {
            let pane = open.pane_at(side);
            SideLayout {
                pane,
                photo: open.photo(pane),
                role: match (open.version(pane), pane) {
                    (Version::Original, _) => "Original",
                    (Version::Edited, _) => "Edited",
                    (Version::Saved, _) if open.paired => "",
                    (Version::Saved, Pane::Reference) => "Reference",
                    (Version::Saved, Pane::Candidate) => "Candidate",
                },
                pinned: !open.paired && open.original.is_none() && pane == Pane::Reference,
                visible: open.solo.is_none_or(|solo| solo == pane),
            }
        };
        let count = open.photos.len();
        let alone = match &open.original {
            Some(_) => Some(open.active),
            None => open.solo,
        };
        let position = match alone {
            Some(solo) => format!("{} of {}", open.index(open.photo(solo)) + 1, count),
            None if open.paired => {
                let (reference, candidate) =
                    (open.index(open.reference), open.index(open.candidate()));
                format!(
                    "{} and {} of {}",
                    reference.min(candidate) + 1,
                    reference.max(candidate) + 1,
                    count
                )
            }
            None => format!(
                "{} of {}",
                open.position + 1,
                open.candidates.len()
            ),
        };
        Some(CompareLayout {
            sides: [side(Side::Left), side(Side::Right)],
            active: open.side_of(open.active),
            position,
            pinned: !open.paired && open.original.is_none(),
            original: open.original.is_some(),
        })
    }

    /// Which version of its photo `pane` shows.
    pub(super) fn version(&self, pane: Pane) -> Version {
        self.open
            .as_ref()
            .map_or(Version::Saved, |open| open.version(pane))
    }

    /// True while both sides show one photo, original beside edited.
    pub(super) fn shows_original(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.original.is_some())
    }

    /// The Original button: the active photo on both sides, its original on
    /// the left and its edit on the right with zoom and pan synced; again,
    /// back to the pair as it was. Pin, promote and one photo alone wait
    /// meanwhile.
    pub(super) fn toggle_original(&mut self) -> Reload {
        match self.open.as_mut() {
            Some(open) if open.original.is_some() => open.hide_original(),
            Some(open) => open.show_original(),
            None => Reload::NONE,
        }
    }

    /// The pane `side` shows (the reference on the left while closed).
    pub(super) fn pane_at(&self, side: Side) -> Pane {
        match self.open.as_ref() {
            Some(open) => open.pane_at(side),
            None if side == Side::Left => Pane::Reference,
            None => Pane::Candidate,
        }
    }

    /// The side showing `pane` (the reference on the left while closed).
    pub(super) fn side_of(&self, pane: Pane) -> Side {
        match self.open.as_ref() {
            Some(open) => open.side_of(pane),
            None if pane == Pane::Reference => Side::Left,
            None => Side::Right,
        }
    }

    /// Open Compare on one photo: `anchor` is the reference and the
    /// candidates are the rest of the gallery `view` (in gallery order),
    /// starting with the photo after it. Escape returns the one-photo
    /// selection.
    pub(super) fn open_on_view(
        &mut self,
        view: &[PhotoId],
        anchor: PhotoId,
        scroll: f64,
    ) -> Result<CompareSessionId, OpenRefused> {
        if !view.contains(&anchor) {
            return Err(OpenRefused::TooFewPhotos);
        }
        let id = self.open(view, Some(anchor), scroll)?;
        if let Some(open) = self.open.as_mut() {
            open.return_to.selection = vec![anchor];
        }
        Ok(id)
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    #[cfg(test)]
    pub(super) fn id(&self) -> Option<CompareSessionId> {
        self.open.as_ref().map(|open| open.id)
    }

    /// The photo `pane` shows.
    pub(super) fn photo(&self, pane: Pane) -> Option<PhotoId> {
        Some(self.open.as_ref()?.photo(pane))
    }

    /// The current candidate's place among the candidates and their count,
    /// e.g. (0, 3) for "1 of 3".
    #[cfg(test)]
    pub(super) fn candidate_position(&self) -> Option<(usize, usize)> {
        let open = self.open.as_ref()?;
        Some((open.position, open.candidates.len()))
    }

    /// The ticket for a request started now for `pane`'s photo.
    pub(super) fn ticket(&self, pane: Pane) -> Option<PaneTicket> {
        let open = self.open.as_ref()?;
        Some(PaneTicket {
            session: open.id,
            pane,
            generation: open.generations[pane.slot()],
        })
    }

    /// A load of `pane`'s photo started: until its first decode is on screen
    /// ([`CompareSession::pane_ready`]) the pane shows the load's own Fit
    /// layout, not the view the session holds for it.
    pub(super) fn load_started(&mut self, pane: Pane) -> Option<PaneTicket> {
        let ticket = self.ticket(pane)?;
        if let Some(open) = self.open.as_mut() {
            open.loading[pane.slot()] = Some(ticket.generation);
        }
        Some(ticket)
    }

    /// True while `pane`'s current photo is loading.
    pub(super) fn is_loading(&self, pane: Pane) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.loading[pane.slot()] == Some(open.generations[pane.slot()]))
    }

    /// `pane` reported its view. `None` when the report is not the user's:
    /// a loading pane's Fit layout or pan, or a pan of a pane that is not
    /// active. Else the view is the pane's (a zoom of a loading pane wins over
    /// the view waiting for it) and the commands move the panes that follow
    /// it (with sync on).
    pub(super) fn view_reported(
        &mut self,
        pane: Pane,
        view: PaneView,
        report: ViewReport,
    ) -> Option<Vec<ViewCommand>> {
        let active = self.active()?;
        let loading = self.is_loading(pane);
        match report {
            ViewReport::Zoomed if loading && view.zoom == Zoom::Fit => return None,
            ViewReport::Zoomed => self.take_over(pane),
            ViewReport::Panned if loading || active != pane => return None,
            ViewReport::Panned => {}
        }
        Some(self.view_changed(pane, view))
    }

    /// `pane` now shows `view`: the commands for the panes that follow.
    pub(super) fn view_changed(&mut self, pane: Pane, view: PaneView) -> Vec<ViewCommand> {
        let zoomed = self
            .view(pane)
            .is_some_and(|before| before.zoom != view.zoom);
        let followers: Vec<Pane> = self
            .set_view(pane, view)
            .into_iter()
            .filter(|target| *target != pane)
            .collect();
        followers
            .into_iter()
            .filter_map(|target| {
                Some(if zoomed {
                    ViewCommand::ZoomAtPointer {
                        pane: target,
                        zoom: view.zoom,
                    }
                } else {
                    ViewCommand::Apply {
                        pane: target,
                        view,
                        ticket: self.ticket(target)?,
                    }
                })
            })
            .collect()
    }

    /// The user's own command on `pane` (the slider, 1:1, a zoom of their
    /// own) wins over the view waiting for its load.
    pub(super) fn take_over(&mut self, pane: Pane) {
        if let Some(open) = self.open.as_mut() {
            open.loading[pane.slot()] = None;
        }
    }

    /// `pane`'s first decode is on screen: the view waiting for it, once,
    /// unless it is Fit (the load already shows Fit). `None` when the pane
    /// was not loading its current photo.
    pub(super) fn pane_ready(&mut self, pane: Pane) -> Option<PaneView> {
        if !self.is_loading(pane) {
            return None;
        }
        let open = self.open.as_mut()?;
        open.loading[pane.slot()] = None;
        Some(open.views[pane.slot()]).filter(|view| *view != PaneView::FIT)
    }

    /// True while a result for `ticket` may still be shown: same session,
    /// and that pane has not changed photo since.
    pub(super) fn is_current(&self, ticket: PaneTicket) -> bool {
        self.open.as_ref().is_some_and(|open| {
            open.id == ticket.session && open.generations[ticket.pane.slot()] == ticket.generation
        })
    }

    /// Step to the previous (`direction < 0`) or next candidate. Stops at
    /// the ends like the viewer. Only the candidate pane reloads. Unpinned,
    /// both panes move to the next (or previous) pair.
    pub(super) fn step_candidate(&mut self, direction: i32) -> Reload {
        let Some(open) = self.open.as_mut() else {
            return Reload::NONE;
        };
        if open.original.is_some() {
            return open.step_original(direction);
        }
        if let Some(pane) = open.solo {
            return open.step_solo(pane, direction);
        }
        if open.paired {
            let reload = open.step_pair(direction);
            return open.pair_on_the_left(reload);
        }
        let target = if direction < 0 {
            open.position.saturating_sub(1)
        } else if direction > 0 {
            (open.position + 1).min(open.candidates.len() - 1)
        } else {
            open.position
        };
        if target == open.position {
            return Reload::NONE;
        }
        open.position = target;
        open.bump(Reload::CANDIDATE)
    }

    /// Every photo Compare browses, in gallery order.
    pub(super) fn photos(&self) -> &[PhotoId] {
        self.open.as_ref().map_or(&[], |open| &open.photos)
    }

    /// Show the browsed `photo` (a click in the photostrip): side by side on
    /// the unpinned or active side ([`Open::show_beside`]), else in the one
    /// photo shown alone or original beside edited.
    pub(super) fn show_photo(&mut self, photo: PhotoId) -> Reload {
        let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.photos.contains(&photo))
        else {
            return Reload::NONE;
        };
        if open.original.is_some() {
            return if open.photo(open.active) == photo {
                Reload::NONE
            } else {
                open.show_original_of(photo)
            };
        }
        let Some(solo) = open.solo else {
            return open.show_beside(photo);
        };
        let hidden = match solo {
            Pane::Reference => open.candidate(),
            Pane::Candidate => open.reference,
        };
        // The pinned photo keeps its own, hidden side.
        if open.photo(solo) == photo || (!open.paired && photo == hidden) {
            return Reload::NONE;
        }
        open.show_solo(solo, open.index(photo))
    }

    /// Promote the candidate: it becomes the reference and the old reference
    /// takes its place among the candidates. Views and the active pane stay
    /// with the panes.
    pub(super) fn promote(&mut self) -> Reload {
        let Some(open) = self
            .open
            .as_mut()
            .filter(|open| !open.paired && open.original.is_none())
        else {
            return Reload::NONE;
        };
        let position = open.position;
        std::mem::swap(&mut open.reference, &mut open.candidates[position]);
        open.bump(Reload::BOTH)
    }

    /// Pin the candidate's side: the candidate becomes the reference and the
    /// old reference takes its place among the candidates, like
    /// [`CompareSession::promote`], but the photos stay on their sides, so
    /// nothing reloads: the panes swap roles. Views and the active pane
    /// follow their photos. Both generations move, so every earlier ticket
    /// is stale. False when Compare is not open.
    pub(super) fn swap_roles(&mut self) -> bool {
        let Some(open) = self.open.as_mut() else {
            return false;
        };
        let (reference, candidate) = (open.candidate(), open.reference);
        open.show(reference, candidate);
        open.views.swap(0, 1);
        let swap = |pane| match pane {
            Pane::Reference => Pane::Candidate,
            Pane::Candidate => Pane::Reference,
        };
        open.active = swap(open.active);
        // A pane shown alone keeps showing its photo, now in the other role.
        open.solo = open.solo.map(swap);
        // The photos stay on their sides: the reference is now on the other.
        open.flipped = !open.flipped;
        open.bump(Reload::BOTH);
        true
    }

    /// Pin `pane`: its photo stays while the other pane steps, and zoom and
    /// pan sync: both panes take the active pane's view. Pinning the
    /// candidate swaps the roles ([`CompareSession::swap_roles`]); true then.
    pub(super) fn pin(&mut self, pane: Pane) -> bool {
        let Some(open) = self.open.as_mut().filter(|open| open.original.is_none()) else {
            return false;
        };
        open.paired = false;
        open.resume_from = None;
        let swapped = pane == Pane::Candidate && self.swap_roles();
        if let Some(open) = self.open.as_mut() {
            let view = open.views[open.active.slot()];
            open.views = [view; 2];
        }
        swapped
    }

    /// Show `left` (the reference) beside `right` (the candidate), both
    /// among the browsed photos, unpinned. False (nothing changes) when
    /// either is missing or they are the same photo.
    pub(super) fn show_pair(&mut self, left: PhotoId, right: PhotoId) -> bool {
        let Some(open) = self.open.as_mut() else {
            return false;
        };
        if left == right || !open.photos.contains(&left) || !open.photos.contains(&right) {
            return false;
        }
        open.show(left, right);
        open.paired = true;
        open.resume_from = None;
        open.views = [PaneView::FIT; 2];
        open.bump(Reload::BOTH);
        true
    }

    /// Compare was opened from the viewer: closing selects the current
    /// photo in the grid (the viewer's photo is no longer the selection).
    pub(super) fn opened_from_viewer(&mut self) {
        if let Some(open) = self.open.as_mut() {
            open.from_viewer = true;
        }
    }

    /// Unpin: steps move both panes to the next pair again, continuing
    /// from the browsed (candidate) photo, and sync ends: each pane keeps
    /// the view it shows and zooms alone. Nothing reloads.
    pub(super) fn unpin(&mut self) {
        if let Some(open) = self
            .open
            .as_mut()
            .filter(|open| !open.paired && open.original.is_none())
        {
            open.paired = true;
            open.resume_from = Some(open.candidate());
        }
    }

    /// True while no pane is pinned.
    pub(super) fn is_paired(&self) -> Option<bool> {
        self.open.as_ref().map(|open| open.paired)
    }

    /// The reference's and the candidate's places among every photo, and
    /// their count, e.g. (0, 1, 5) for "1 and 2 of 5".
    pub(super) fn pair_position(&self) -> Option<(usize, usize, usize)> {
        let open = self.open.as_ref()?;
        Some((
            open.index(open.reference),
            open.index(open.candidate()),
            open.photos.len(),
        ))
    }

    pub(super) fn active(&self) -> Option<Pane> {
        self.open.as_ref().map(|open| open.active)
    }

    /// Make `pane` active. True when it changed.
    pub(super) fn set_active(&mut self, pane: Pane) -> bool {
        let Some(open) = self.open.as_mut() else {
            return false;
        };
        let changed = open.active != pane;
        open.active = pane;
        changed
    }

    /// The pane shown alone, if any.
    pub(super) fn solo(&self) -> Option<Pane> {
        self.open.as_ref().and_then(|open| open.solo)
    }

    /// Double-click on `pane`: show it alone (it becomes active), or, when
    /// one pane is shown alone, go back to side by side. Returns the hidden
    /// pane to load when its photo changed meanwhile.
    pub(super) fn toggle_solo(&mut self, pane: Pane) -> Reload {
        let Some(open) = self.open.as_mut().filter(|open| open.original.is_none()) else {
            return Reload::NONE;
        };
        match open.solo.take() {
            None => {
                open.solo = Some(pane);
                open.active = pane;
                Reload::NONE
            }
            Some(shown) => {
                open.active = shown;
                let reload = if std::mem::take(&mut open.hidden_stale) {
                    Reload::pane(match shown {
                        Pane::Reference => Pane::Candidate,
                        Pane::Candidate => Pane::Reference,
                    })
                } else {
                    Reload::NONE
                };
                // Side by side again, pairs start on the left.
                if open.paired && std::mem::take(&mut open.flipped) {
                    Reload::BOTH
                } else {
                    reload
                }
            }
        }
    }

    /// Zoom and pan sync: always while a side is pinned, and while
    /// browsing pairs when the Sync toggle is on.
    pub(super) fn sync(&self) -> Option<bool> {
        self.open.as_ref().map(Open::synced)
    }

    /// Escape or mouse Back: step back one layer. A zoomed pane goes back to
    /// Fit first (with a view waiting for a load), then original beside
    /// edited or one photo shown alone goes back to the pair, and only then Compare closes (the
    /// adapter calls [`CompareSession::close`]).
    pub(super) fn back(&mut self) -> Back {
        let Some(open) = self.open.as_mut() else {
            return Back::Close;
        };
        let zoomed: Vec<Pane> = [Pane::Reference, Pane::Candidate]
            .into_iter()
            .filter(|pane| open.views[pane.slot()].zoom != Zoom::Fit)
            .collect();
        if !zoomed.is_empty() {
            for pane in &zoomed {
                open.views[pane.slot()] = PaneView::FIT;
                open.loading[pane.slot()] = None;
            }
            return Back::Fit(zoomed);
        }
        if open.original.is_some() {
            return Back::Pair(open.hide_original());
        }
        match open.solo {
            Some(solo) => Back::Pair(self.toggle_solo(solo)),
            None => Back::Close,
        }
    }

    /// A double-click on a photo zooms it (and the other photo follows)
    /// while the Sync toggle is on, pinned or not, and always original beside
    /// edited; otherwise it shows that photo alone
    /// ([`CompareSession::toggle_solo`]).
    pub(super) fn double_click_zooms(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.sync_unpinned || open.original.is_some())
    }

    /// The Sync toggle, for browsing pairs (a pin syncs anyway). Turning it
    /// on gives both panes the active pane's view.
    pub(super) fn set_sync_unpinned(&mut self, on: bool) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if on && !open.synced() {
            let view = open.views[open.active.slot()];
            open.views = [view; 2];
        }
        open.sync_unpinned = on;
    }

    pub(super) fn view(&self, pane: Pane) -> Option<PaneView> {
        self.open.as_ref().map(|open| open.views[pane.slot()])
    }

    /// The user zoomed or panned `pane`. Returns the panes whose view
    /// changed: both with sync on, else only `pane`. Views are not pixels,
    /// so no generation moves.
    pub(super) fn set_view(&mut self, pane: Pane, view: PaneView) -> Vec<Pane> {
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        let panes = if open.synced() {
            vec![Pane::Reference, Pane::Candidate]
        } else {
            vec![pane]
        };
        let changed: Vec<Pane> = panes
            .into_iter()
            .filter(|pane| open.views[pane.slot()] != view)
            .collect();
        for pane in &changed {
            open.views[pane.slot()] = view;
        }
        changed
    }

    /// A photo's pixels changed (recipe, rotation, file replaced): the panes
    /// showing it reload; the other pane's results stay current.
    pub(super) fn photo_changed(&mut self, photo: PhotoId) -> Reload {
        let Some(open) = self.open.as_mut() else {
            return Reload::NONE;
        };
        let reload = Reload {
            reference: open.photo(Pane::Reference) == photo,
            candidate: open.photo(Pane::Candidate) == photo,
        };
        open.bump(reload)
    }

    /// A photo left the library or was trashed. A removed candidate is
    /// dropped (the next one takes its place, or the previous at the end); a
    /// removed reference is replaced by the current candidate. Fewer than
    /// two photos left closes Compare. Browsing pairs, the new pair starts
    /// on the left. Original beside edited ends when its photo is the one
    /// removed; else it stays and only the pair behind it changes.
    pub(super) fn photo_removed(&mut self, photo: PhotoId) -> Removal {
        let Some(open) = self.open.as_mut().filter(|open| open.original.is_some()) else {
            return self.remove_from_pair(photo);
        };
        let shown = (
            open.original.clone(),
            open.active,
            open.views,
            open.generations,
            open.loading,
        );
        let ends = open.photo(open.active) == photo;
        open.restore_pair();
        let removal = self.remove_from_pair(photo);
        let Some(open) = self.open.as_mut() else {
            return removal;
        };
        if ends {
            return Removal::Reload(open.hide_original());
        }
        let pair_views = open.views;
        (
            open.original,
            open.active,
            open.views,
            open.generations,
            open.loading,
        ) = shown;
        open.solo = None;
        if let Some(original) = open.original.as_mut() {
            original.views = pair_views;
        }
        match removal {
            Removal::Reload(_) => Removal::Reload(Reload::NONE),
            removal => removal,
        }
    }

    fn remove_from_pair(&mut self, photo: PhotoId) -> Removal {
        match self.remove_photo(photo) {
            Removal::Reload(reload) => match self.open.as_mut() {
                Some(open) => Removal::Reload(open.pair_on_the_left(reload)),
                None => Removal::Reload(reload),
            },
            removal => removal,
        }
    }

    fn remove_photo(&mut self, photo: PhotoId) -> Removal {
        let Some(open) = self.open.as_mut() else {
            return Removal::Unchanged;
        };
        open.return_to.selection.retain(|&id| id != photo);
        // Browsing pairs, a shown photo's pair keeps its place among the
        // remaining photos: where the earlier of the two was.
        let shown_candidate = open.candidate();
        let pair_start = (open.paired && (photo == open.reference || photo == shown_candidate))
            .then(|| open.index(open.reference).min(open.index(shown_candidate)));
        open.photos.retain(|&id| id != photo);
        if open.resume_from == Some(photo) {
            open.resume_from = None;
        }
        if open.return_to.anchor == Some(photo) {
            open.return_to.anchor = None;
        }
        if let Some(start) = pair_start {
            if open.photos.len() < 2 {
                return self.closed_after_removal();
            }
            let first = start.min(open.photos.len() - 2);
            let (reference, candidate) = (open.photos[first], open.photos[first + 1]);
            let reload = Reload {
                reference: reference != open.reference,
                candidate: candidate != shown_candidate,
            };
            open.show(reference, candidate);
            open.views = [PaneView::FIT; 2];
            // One pane shown alone loads now; the hidden one on the way back.
            let reload = match open.solo {
                Some(solo) => {
                    let (shown, hidden) = match solo {
                        Pane::Reference => (reload.reference, reload.candidate),
                        Pane::Candidate => (reload.candidate, reload.reference),
                    };
                    open.bump(reload);
                    open.hidden_stale |= hidden;
                    return Removal::Reload(if shown {
                        Reload::pane(solo)
                    } else {
                        Reload::NONE
                    });
                }
                None => reload,
            };
            return Removal::Reload(open.bump(reload));
        }
        let reload = if open.reference == photo {
            if open.candidates.len() < 2 {
                return self.closed_after_removal();
            }
            open.reference = open.candidates.remove(open.position);
            open.position = open.position.min(open.candidates.len() - 1);
            Reload::BOTH
        } else if let Some(index) = open.candidates.iter().position(|&id| id == photo) {
            if open.candidates.len() < 2 {
                return self.closed_after_removal();
            }
            open.candidates.remove(index);
            if index < open.position {
                open.position -= 1;
            }
            open.position = open.position.min(open.candidates.len() - 1);
            if open.candidate() == shown_candidate {
                Reload::NONE
            } else {
                Reload::CANDIDATE
            }
        } else {
            return Removal::Unchanged;
        };
        Removal::Reload(open.bump(reload))
    }

    fn closed_after_removal(&mut self) -> Removal {
        let open = self.open.take().expect("open");
        Removal::Closed(open.return_to)
    }

    /// Escape: Compare closes and returns where the gallery was. `None` when
    /// it was not open. Every ticket of the session is stale from now on.
    /// Compare returns to the gallery on the current (active) photo,
    /// wherever it was opened. A selection of several is kept as it was;
    /// a one-photo selection (or a Compare opened in the viewer) moves to
    /// the current photo.
    pub(super) fn close(&mut self) -> Option<GalleryReturn> {
        let open = self.open.as_ref()?;
        self.last_pair = Some(if open.flipped {
            (open.candidate(), open.reference)
        } else {
            (open.reference, open.candidate())
        });
        self.open.take().map(|open| {
            let mut return_to = open.return_to.clone();
            let active = open.photo(open.active);
            return_to.anchor = Some(active);
            if open.from_viewer || return_to.selection.len() <= 1 {
                return_to.selection = vec![active];
            }
            return_to
        })
    }

    /// Another library opened: Compare ends without restoring a selection
    /// that belongs to the old library. True when it was open.
    pub(super) fn library_switched(&mut self) -> bool {
        self.last_pair = None;
        self.open.take().is_some()
    }

    #[cfg(test)]
    fn candidates(&self) -> Vec<PhotoId> {
        self.open
            .as_ref()
            .map(|open| open.candidates.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare open with the reference pinned: steps move the candidate.
    fn opened(selection: &[PhotoId], anchor: Option<PhotoId>) -> CompareSession {
        let mut session = CompareSession::default();
        session.open(selection, anchor, 0.0).unwrap();
        session.pin(Pane::Reference);
        session
    }

    fn shown(session: &CompareSession) -> (PhotoId, PhotoId) {
        (
            session.photo(Pane::Reference).unwrap(),
            session.photo(Pane::Candidate).unwrap(),
        )
    }

    #[test]
    fn open_orders_the_selection_from_the_anchor() {
        // (selection in gallery order, anchor, reference, candidates, first candidate)
        let cases: &[(&[PhotoId], Option<PhotoId>, PhotoId, &[PhotoId], PhotoId)] = &[
            (&[1, 2, 3], None, 1, &[2, 3], 2),
            (&[1, 2, 3], Some(2), 2, &[1, 3], 3),
            (&[1, 2, 3], Some(3), 3, &[1, 2], 2),
            (&[1, 2, 3], Some(9), 1, &[2, 3], 2),
            (&[4, 4, 5, 4], Some(5), 5, &[4], 4),
        ];
        for &(selection, anchor, reference, candidates, first) in cases {
            let session = opened(selection, anchor);
            assert_eq!(
                (shown(&session), session.candidates()),
                ((reference, first), candidates.to_vec()),
                "selection {selection:?} anchor {anchor:?}"
            );
        }
    }

    #[test]
    fn open_needs_two_distinct_photos_and_one_session_at_a_time() {
        let mut session = CompareSession::default();
        assert_eq!(session.open(&[], None, 0.0), Err(OpenRefused::TooFewPhotos));
        assert_eq!(
            session.open(&[7, 7], None, 0.0),
            Err(OpenRefused::TooFewPhotos)
        );
        assert!(!session.is_open());
        session.open(&[1, 2], None, 0.0).unwrap();
        assert_eq!(
            session.open(&[3, 4], None, 0.0),
            Err(OpenRefused::AlreadyOpen)
        );
        assert_eq!(shown(&session), (1, 2));
    }

    #[test]
    fn candidate_navigation_stops_at_the_ends_and_reloads_only_the_candidate() {
        let mut session = opened(&[1, 2, 3, 4], None);
        let reference = session.ticket(Pane::Reference).unwrap();
        let candidate = session.ticket(Pane::Candidate).unwrap();
        assert_eq!(session.step_candidate(-1), Reload::NONE, "already first");
        assert!(session.is_current(candidate));
        assert_eq!(session.step_candidate(1), Reload::CANDIDATE);
        assert_eq!(shown(&session), (1, 3));
        assert!(!session.is_current(candidate), "old candidate result shown");
        assert!(
            session.is_current(reference),
            "candidate change made the reference stale"
        );
        session.step_candidate(1);
        assert_eq!(session.step_candidate(1), Reload::NONE, "already last");
        assert_eq!(
            (shown(&session), session.candidate_position()),
            ((1, 4), Some((2, 3)))
        );
    }

    #[test]
    fn a_photo_from_the_strip_replaces_the_unpinned_or_active_side() {
        let photos: Vec<PhotoId> = (1..=8).collect();
        let sides = |session: &CompareSession| {
            let layout = session.layout().unwrap();
            (layout.sides.map(|side| side.photo), layout.active)
        };
        // Nothing pinned: the active side, again and again.
        let mut session = opened(&photos, Some(1));
        session.unpin();
        assert_eq!(session.show_photo(5), Reload::pane(Pane::Reference));
        assert_eq!(sides(&session), ([5, 2], Side::Left));
        assert_eq!(session.show_photo(7), Reload::pane(Pane::Reference));
        assert_eq!(sides(&session), ([7, 2], Side::Left));
        // A photo already shown only becomes active; its side is next.
        assert_eq!(session.show_photo(2), Reload::NONE);
        assert_eq!(sides(&session), ([7, 2], Side::Right));
        assert_eq!(session.show_photo(3), Reload::pane(Pane::Candidate));
        assert_eq!(sides(&session), ([7, 3], Side::Right));
        assert_eq!(session.layout().unwrap().position, "3 and 7 of 8");
        // Pinned on the right: the left side, whichever is active.
        session.pin(Pane::Candidate);
        assert_eq!(sides(&session), ([7, 3], Side::Right));
        assert_eq!(session.show_photo(1), Reload::pane(Pane::Candidate));
        assert_eq!(sides(&session), ([1, 3], Side::Left));
        assert_eq!(session.show_photo(3), Reload::NONE, "the pinned photo");
        assert_eq!(sides(&session), ([1, 3], Side::Right));
        // One photo alone keeps the pinned one out.
        session.toggle_solo(Pane::Candidate);
        assert_eq!(session.show_photo(3), Reload::NONE);
        assert_eq!(session.show_photo(6), Reload::pane(Pane::Candidate));
        assert_eq!(session.photo(Pane::Candidate), Some(6));
        session.toggle_solo(Pane::Candidate);
        assert_eq!(sides(&session), ([6, 3], Side::Left));
        // Original beside edited shows it on both sides; the pair waits.
        session.toggle_original();
        assert_eq!(session.show_photo(8), Reload::BOTH);
        assert_eq!(sides(&session).0, [8, 8]);
        session.toggle_original();
        assert_eq!(sides(&session).0, [6, 3]);
        assert_eq!(session.show_photo(99), Reload::NONE, "not browsed");
    }

    #[test]
    fn promote_swaps_reference_and_candidate_in_place() {
        let mut session = opened(&[1, 2, 3, 4], None);
        session.step_candidate(1);
        let reference = session.ticket(Pane::Reference).unwrap();
        assert_eq!(session.promote(), Reload::BOTH);
        assert_eq!(shown(&session), (3, 1));
        assert_eq!(session.candidates(), vec![2, 1, 4]);
        assert!(!session.is_current(reference));
        // Navigation continues from the same place.
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 4));
        // Promoting back restores the reference.
        session.step_candidate(-1);
        session.promote();
        assert_eq!(shown(&session), (1, 3));
    }

    /// Pinning the browsed side: its photo becomes the reference where it
    /// is, the old reference becomes the browsed candidate, and nothing
    /// reloads. Views and the active pane follow the photos (they swap
    /// roles), and every earlier ticket is stale.
    #[test]
    fn swapping_roles_pins_the_candidate_without_reloading() {
        let mut session = opened(&[1, 2, 3, 4], None);
        session.step_candidate(1);
        let zoomed = PaneView {
            zoom: Zoom::OneToOne,
            center: (0.2, 0.8),
        };
        session.set_view(Pane::Candidate, zoomed);
        session.set_active(Pane::Candidate);
        let candidate = session.ticket(Pane::Candidate).unwrap();
        assert!(session.swap_roles());
        assert_eq!(shown(&session), (3, 1), "3 is pinned, 1 is browsed");
        assert_eq!(
            session.candidates(),
            vec![1, 2, 4],
            "the others stay in gallery order"
        );
        assert_eq!(
            session.view(Pane::Reference),
            Some(zoomed),
            "the view stays with photo 3"
        );
        assert_eq!(
            session.view(Pane::Candidate),
            Some(zoomed),
            "pinned: both panes show the synced view"
        );
        assert_eq!(
            session.active(),
            Some(Pane::Reference),
            "still the photo 3 side"
        );
        assert!(!session.is_current(candidate));
        // Browsing goes on in gallery order from the old reference.
        assert_eq!(
            session.step_candidate(1),
            Reload {
                reference: false,
                candidate: true
            }
        );
        assert_eq!(shown(&session), (3, 2));
        // Closed: nothing to swap.
        session.close();
        assert!(!session.swap_roles());
    }

    #[test]
    fn active_pane_starts_on_the_reference_and_survives_navigation() {
        let mut session = opened(&[1, 2, 3], None);
        assert_eq!(session.active(), Some(Pane::Reference));
        assert!(session.set_active(Pane::Candidate));
        assert!(!session.set_active(Pane::Candidate));
        session.step_candidate(1);
        session.promote();
        assert_eq!(session.active(), Some(Pane::Candidate));
        assert_eq!(CompareSession::default().active(), None);
    }

    /// Unpinned, each pane zooms alone and a new pair opens at Fit; a pin
    /// syncs both panes (they take the active pane's view), and unpinning
    /// lets them go their own way again.
    #[test]
    fn views_sync_only_while_a_side_is_pinned() {
        let one_to_one = PaneView {
            zoom: Zoom::OneToOne,
            center: (0.25, 0.75),
        };
        let scaled = PaneView {
            zoom: Zoom::Scale(1.5),
            center: (0.5, 0.5),
        };
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4, 5], None, 0.0).unwrap();
        assert_eq!(session.sync(), Some(false), "pairs never sync");
        assert_eq!(
            session.set_view(Pane::Candidate, one_to_one),
            vec![Pane::Candidate]
        );
        assert_eq!(session.view(Pane::Reference), Some(PaneView::FIT));
        // The next pair opens at Fit.
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 4));
        assert_eq!(session.view(Pane::Candidate), Some(PaneView::FIT));

        // Pinned: both take the active pane's view and move together.
        session.set_view(Pane::Candidate, scaled);
        session.set_active(Pane::Candidate);
        session.pin(Pane::Reference);
        assert_eq!(session.sync(), Some(true));
        assert_eq!(session.view(Pane::Reference), Some(scaled));
        assert_eq!(
            session.set_view(Pane::Reference, one_to_one),
            vec![Pane::Reference, Pane::Candidate]
        );
        // A candidate change keeps the inspected spot (culling).
        session.step_candidate(1);
        assert_eq!(session.view(Pane::Candidate), Some(one_to_one));

        // Unpinned again: each keeps its view and moves alone.
        session.unpin();
        assert_eq!(session.sync(), Some(false));
        assert_eq!(
            session.set_view(Pane::Candidate, scaled),
            vec![Pane::Candidate]
        );
        assert_eq!(session.view(Pane::Reference), Some(one_to_one));

        // The Sync toggle syncs unpinned panes too: both take the active
        // pane's view and move together; off, they move alone again.
        session.set_active(Pane::Candidate);
        session.set_sync_unpinned(true);
        assert_eq!(session.sync(), Some(true));
        assert_eq!(session.view(Pane::Reference), Some(scaled));
        assert_eq!(
            session.set_view(Pane::Candidate, one_to_one),
            vec![Pane::Reference, Pane::Candidate]
        );
        session.set_sync_unpinned(false);
        assert_eq!(
            session.set_view(Pane::Candidate, scaled),
            vec![Pane::Candidate]
        );
    }

    #[test]
    fn view_changes_never_make_pixels_stale() {
        let mut session = opened(&[1, 2], None);
        let tickets = [Pane::Reference, Pane::Candidate].map(|pane| session.ticket(pane).unwrap());
        session.set_view(
            Pane::Reference,
            PaneView {
                zoom: Zoom::OneToOne,
                center: (0.1, 0.1),
            },
        );
        session.unpin();
        session.set_active(Pane::Candidate);
        assert!(tickets.iter().all(|&ticket| session.is_current(ticket)));
    }

    #[test]
    fn a_changed_photo_reloads_only_its_pane() {
        let mut session = opened(&[1, 2, 3], None);
        let reference = session.ticket(Pane::Reference).unwrap();
        let candidate = session.ticket(Pane::Candidate).unwrap();
        assert_eq!(session.photo_changed(2), Reload::CANDIDATE);
        assert!(session.is_current(reference));
        assert!(!session.is_current(candidate));
        assert_eq!(session.photo_changed(3), Reload::NONE, "not shown");
        assert_eq!(session.photo_changed(1), Reload::pane(Pane::Reference));
        assert!(!session.is_current(reference));
    }

    #[test]
    fn removing_photos_keeps_compare_going_until_two_are_left() {
        // Selection 1..=5, reference 1, candidate 3 (position 1).
        let mut session = opened(&[1, 2, 3, 4, 5], Some(1));
        session.step_candidate(1);
        assert_eq!(shown(&session), (1, 3));

        assert_eq!(session.photo_removed(9), Removal::Unchanged);
        // A candidate before the shown one: the shown one stays.
        assert_eq!(session.photo_removed(2), Removal::Reload(Reload::NONE));
        assert_eq!(
            (shown(&session), session.candidates()),
            ((1, 3), vec![3, 4, 5])
        );
        // The shown candidate: the next one takes its place.
        let reference = session.ticket(Pane::Reference).unwrap();
        assert_eq!(session.photo_removed(3), Removal::Reload(Reload::CANDIDATE));
        assert_eq!(shown(&session), (1, 4));
        assert!(session.is_current(reference));
        // The reference: the shown candidate becomes the reference.
        assert_eq!(session.photo_removed(1), Removal::Reload(Reload::BOTH));
        assert_eq!((shown(&session), session.candidates()), ((4, 5), vec![5]));
        // Down to one photo: Compare closes, the removed photos are no longer
        // selected and the removed anchor is dropped.
        assert_eq!(
            session.photo_removed(5),
            Removal::Closed(GalleryReturn {
                selection: vec![4],
                anchor: None,
                scroll: 0.0,
            })
        );
        assert!(!session.is_open());
    }

    #[test]
    fn removing_the_last_candidate_shows_the_previous_one() {
        let mut session = opened(&[1, 2, 3], None);
        session.step_candidate(1);
        assert_eq!(session.photo_removed(3), Removal::Reload(Reload::CANDIDATE));
        assert_eq!(shown(&session), (1, 2));
    }

    #[test]
    /// Escape from a gallery Compare returns to the gallery: a selection of
    /// several keeps its selection and scroll; the current photo is the
    /// anchor. No viewer.
    fn escape_returns_the_gallery_selection_and_scroll() {
        let mut session = CompareSession::default();
        session.open(&[5, 6, 7], Some(6), 420.0).unwrap();
        session.set_active(Pane::Candidate);
        let ticket = session.ticket(Pane::Candidate).unwrap();
        assert_eq!(
            session.close(),
            Some(GalleryReturn {
                selection: vec![5, 6, 7],
                anchor: Some(7),
                scroll: 420.0,
            })
        );
        assert!(
            !session.is_current(ticket),
            "a closed session's result shown"
        );
        assert_eq!(session.close(), None);
    }

    /// Compare opens unpinned: a step moves both panes to the next pair
    /// (1+2, 3+4, 5+6; an odd end shows the last two). Pinning a pane keeps
    /// its photo and steps only the other; unpinning steps pairs again from
    /// the photos shown.
    #[test]
    fn unpinned_steps_move_pairs_and_a_pin_keeps_one_photo() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4, 5], Some(1), 0.0).unwrap();
        assert_eq!(session.is_paired(), Some(true));
        assert_eq!(shown(&session), (1, 2));
        assert_eq!(session.step_candidate(1), Reload::BOTH);
        assert_eq!(shown(&session), (3, 4));
        session.step_candidate(1);
        assert_eq!(shown(&session), (4, 5), "the odd end shows the last two");
        assert_eq!(session.step_candidate(1), Reload::NONE);
        session.step_candidate(-1);
        assert_eq!(shown(&session), (2, 3));
        session.step_candidate(-1);
        assert_eq!(shown(&session), (1, 2), "the start shows the first two");
        assert_eq!(session.pair_position(), Some((0, 1, 5)));
        // Pin the reference: only the candidate steps, through every photo.
        session.step_candidate(1);
        assert!(!session.pin(Pane::Reference), "nothing swaps");
        assert_eq!(session.is_paired(), Some(false));
        assert_eq!(shown(&session), (3, 4));
        assert_eq!(session.step_candidate(1), Reload::CANDIDATE);
        assert_eq!(shown(&session), (3, 5));
        session.step_candidate(-1);
        session.step_candidate(-1);
        assert_eq!(shown(&session), (3, 2));
        // Unpin: pairs again, continuing from the browsed photo (2), not
        // from the pinned one.
        session.unpin();
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 4), "the two after 2");
        session.pin(Pane::Reference);
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 5));
        session.unpin();
        session.step_candidate(-1);
        assert_eq!(shown(&session), (3, 4), "the two before 5");
        // Pin the candidate: it becomes the reference where it stands.
        session.step_candidate(-1);
        assert_eq!(shown(&session), (1, 2));
        assert!(session.pin(Pane::Candidate), "the roles swap");
        assert_eq!(shown(&session), (2, 1));
        session.step_candidate(1);
        assert_eq!(shown(&session), (2, 3));
        // Promote means nothing while unpinned.
        session.unpin();
        assert_eq!(session.promote(), Reload::NONE);
    }

    /// One photo selected: it is the pinned reference and the other side
    /// browses the whole view from the next photo on. Escape returns the
    /// one-photo selection, not the view.
    #[test]
    fn one_photo_browses_the_whole_view_and_returns_its_selection() {
        let mut session = CompareSession::default();
        session.open_on_view(&[1, 2, 3, 4, 5], 3, 80.0).unwrap();
        session.pin(Pane::Reference);
        session.set_active(Pane::Candidate);
        assert_eq!(shown(&session), (3, 4));
        assert_eq!(session.candidate_position(), Some((2, 4)));
        session.step_candidate(-1);
        session.step_candidate(-1);
        assert_eq!(shown(&session), (3, 1));
        // The last photo has no next one: the previous is shown.
        let mut last = CompareSession::default();
        last.open_on_view(&[1, 2, 3], 3, 0.0).unwrap();
        assert_eq!(shown(&last), (3, 2));
        assert_eq!(
            session.close(),
            Some(GalleryReturn {
                selection: vec![1],
                anchor: Some(1),
                scroll: 80.0,
            })
        );
        // A view of one photo, or a photo not in the view, has nothing to
        // compare.
        assert_eq!(
            session.open_on_view(&[3], 3, 0.0),
            Err(OpenRefused::TooFewPhotos)
        );
        assert_eq!(
            session.open_on_view(&[1, 2], 3, 0.0),
            Err(OpenRefused::TooFewPhotos)
        );
    }

    /// Opened from the viewer: Escape still goes to the grid (one Esc out),
    /// which selects the photo last selected (active) in Compare.
    #[test]
    fn compare_from_the_viewer_returns_to_the_grid() {
        let mut session = CompareSession::default();
        session.open_on_view(&[1, 2, 3, 4], 2, 0.0).unwrap();
        session.opened_from_viewer();
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 4));
        session.set_active(Pane::Candidate);
        assert_eq!(
            session.close(),
            Some(GalleryReturn {
                selection: vec![4],
                anchor: Some(4),
                scroll: 0.0,
            })
        );
    }

    /// A double-click shows one pane alone: steps then move that pane one
    /// photo at a time (pinned, past the other side's locked photo), only
    /// the shown pane loads, and the next double-click goes back to side by
    /// side on the pair with the photo browsed to; the hidden pane loads
    /// then, if its photo changed.
    #[test]
    fn a_solo_pane_steps_one_photo_at_a_time_and_returns_to_its_pair() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4, 5], None, 0.0).unwrap();
        assert_eq!(shown(&session), (1, 2));
        assert_eq!(session.toggle_solo(Pane::Candidate), Reload::NONE);
        assert_eq!(session.solo(), Some(Pane::Candidate));
        assert_eq!(session.active(), Some(Pane::Candidate));
        assert_eq!(session.step_candidate(1), Reload::CANDIDATE);
        assert_eq!(session.photo(Pane::Candidate), Some(3));
        assert_eq!(session.step_candidate(1), Reload::CANDIDATE);
        assert_eq!(session.photo(Pane::Candidate), Some(4));
        assert_eq!(
            session.toggle_solo(Pane::Candidate),
            Reload::pane(Pane::Reference),
            "the hidden pane loads on the way back"
        );
        assert_eq!(session.solo(), None);
        assert_eq!(shown(&session), (3, 4));
        assert_eq!(session.is_paired(), Some(true));

        // Pinned: the solo reference steps past the candidate, stays pinned,
        // and the hidden candidate did not change.
        let mut session = opened(&[1, 2, 3, 4], None);
        assert_eq!(shown(&session), (1, 2));
        session.toggle_solo(Pane::Reference);
        assert_eq!(session.step_candidate(1), Reload::pane(Pane::Reference));
        assert_eq!(session.photo(Pane::Reference), Some(3), "2 is locked");
        assert_eq!(session.step_candidate(-1), Reload::pane(Pane::Reference));
        assert_eq!(session.step_candidate(-1), Reload::NONE, "1 is the first");
        assert_eq!(session.toggle_solo(Pane::Reference), Reload::NONE);
        assert_eq!(shown(&session), (1, 2));
        assert_eq!(session.is_paired(), Some(false));
    }

    /// Browsing pairs, removing a shown photo re-pairs in place: the pair
    /// keeps its position among the remaining photos, in gallery order
    /// (owner, 2026-12-04).
    #[test]
    fn removing_a_shown_photo_while_pairing_repairs_in_place() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4, 5, 6], None, 0.0).unwrap();
        session.step_candidate(1);
        assert_eq!(shown(&session), (3, 4));
        assert_eq!(session.photo_removed(4), Removal::Reload(Reload::CANDIDATE));
        assert_eq!(shown(&session), (3, 5));
        assert_eq!(session.photo_removed(3), Removal::Reload(Reload::BOTH));
        assert_eq!(shown(&session), (5, 6));
        // At the end the last two stay paired, still in gallery order.
        assert_eq!(session.photo_removed(6), Removal::Reload(Reload::BOTH));
        assert_eq!(shown(&session), (2, 5));
        assert_eq!(session.is_paired(), Some(true));
    }

    #[test]
    fn a_library_switch_ends_compare_without_a_return() {
        let mut session = opened(&[1, 2], None);
        let ticket = session.ticket(Pane::Reference).unwrap();
        assert!(session.library_switched());
        assert!(!session.is_open());
        assert!(!session.is_current(ticket));
        assert!(!session.library_switched());
        assert_eq!(session.step_candidate(1), Reload::NONE);
    }

    #[test]
    fn a_reopened_session_never_accepts_the_previous_sessions_results() {
        let mut session = opened(&[1, 2], None);
        let first = session.id();
        let old = session.ticket(Pane::Reference).unwrap();
        session.close();
        session.open(&[1, 2], None, 0.0).unwrap();
        assert_ne!(session.id(), first);
        // Same photos, same pane, same generation number: still stale.
        assert_eq!(
            session.ticket(Pane::Reference).unwrap().generation,
            old.generation
        );
        assert!(!session.is_current(old));
    }

    /// (left photo, right photo) as the layout shows them.
    fn sides(session: &CompareSession) -> (PhotoId, PhotoId) {
        let layout = session.layout().unwrap();
        (layout.sides[0].photo, layout.sides[1].photo)
    }

    #[test]
    fn a_layout_starts_paired_with_the_reference_on_the_left() {
        let mut session = CompareSession::default();
        assert!(session.layout().is_none(), "closed: nothing to show");
        session.open(&[1, 2, 3], Some(1), 0.0).unwrap();
        let layout = session.layout().unwrap();
        assert_eq!(layout.position, "1 and 2 of 3");
        assert!(!layout.pinned);
        assert_eq!(layout.active, Side::Left);
        let [left, right] = layout.sides;
        assert_eq!((left.pane, left.photo), (Pane::Reference, 1));
        assert_eq!((right.pane, right.photo), (Pane::Candidate, 2));
        // Pairs carry no roles and no pins; both sides are shown.
        assert_eq!((left.role, right.role), ("", ""));
        assert!(!left.pinned && !right.pinned);
        assert!(left.visible && right.visible);
    }

    #[test]
    fn pinning_the_right_side_swaps_roles_without_moving_photos() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3], Some(1), 0.0).unwrap();
        // Pinning the left side keeps the reference where it is.
        assert!(!session.pin(session.pane_at(Side::Left)));
        let layout = session.layout().unwrap();
        assert_eq!(sides(&session), (1, 2));
        assert_eq!(
            (layout.sides[0].role, layout.sides[1].role),
            ("Reference", "Candidate")
        );
        assert!(layout.sides[0].pinned && !layout.sides[1].pinned);
        assert!(layout.pinned);
        assert_eq!(layout.position, "1 of 2");
        session.unpin();
        // Pinning the right side: its photo becomes the reference on the right.
        session.show_pair(1, 2);
        assert!(session.pin(session.pane_at(Side::Right)), "the roles swap");
        let layout = session.layout().unwrap();
        assert_eq!(sides(&session), (1, 2), "the photos stay on their sides");
        assert_eq!(session.side_of(Pane::Reference), Side::Right);
        assert_eq!(session.pane_at(Side::Left), Pane::Candidate);
        assert_eq!(
            (layout.sides[0].role, layout.sides[1].role),
            ("Candidate", "Reference")
        );
        assert!(!layout.sides[0].pinned && layout.sides[1].pinned);
        // Stepping browses the left (candidate) side; the right stays.
        session.step_candidate(1);
        assert_eq!(sides(&session), (3, 2));
    }

    #[test]
    fn pairs_start_on_the_left_again_after_a_pin_on_the_right() {
        // A step after unpinning.
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4], Some(1), 0.0).unwrap();
        session.pin(Pane::Candidate);
        session.unpin();
        // Only the browsed side's photo changes (2 stays), yet both sides
        // reload: 2 moves from the right back to the left.
        assert_eq!(session.step_candidate(1), Reload::BOTH);
        assert_eq!(sides(&session), (2, 3));
        assert_eq!(session.side_of(Pane::Reference), Side::Left);
        // Back from one pane shown alone.
        session.pin(Pane::Candidate);
        session.unpin();
        session.toggle_solo(Pane::Reference);
        assert_eq!(session.toggle_solo(Pane::Reference), Reload::BOTH);
        assert_eq!(session.side_of(Pane::Reference), Side::Left);
        // Not flipped: nothing extra reloads.
        session.toggle_solo(Pane::Reference);
        assert_eq!(session.toggle_solo(Pane::Reference), Reload::NONE);
    }

    #[test]
    fn removing_a_shown_photo_after_a_pin_on_the_right_repairs_on_the_left() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3, 4], Some(1), 0.0).unwrap();
        session.pin(Pane::Candidate);
        session.unpin();
        assert_eq!(sides(&session), (1, 2));
        assert_eq!(
            session.photo_removed(1),
            Removal::Reload(Reload::BOTH),
            "the new pair shows in gallery order"
        );
        assert_eq!(sides(&session), (2, 3));
        assert_eq!(session.side_of(Pane::Reference), Side::Left);
    }

    #[test]
    fn one_pane_alone_hides_the_other_and_counts_its_photo() {
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3], Some(1), 0.0).unwrap();
        session.toggle_solo(Pane::Candidate);
        let layout = session.layout().unwrap();
        assert_eq!(layout.position, "2 of 3");
        assert!(!layout.sides[0].visible && layout.sides[1].visible);
        assert_eq!(layout.active, Side::Right);
    }

    #[test]
    fn reopening_on_a_photo_of_the_last_pair_shows_it_on_the_same_sides() {
        let mut session = CompareSession::default();
        session.open_on_view(&[1, 2, 3, 4], 1, 0.0).unwrap();
        session.pin(Pane::Candidate);
        assert_eq!(sides(&session), (1, 2), "2 is pinned on the right");
        session.close();
        // Reopened on the right photo: same sides, that photo current.
        session.open_on_view(&[1, 2, 3, 4], 2, 0.0).unwrap();
        assert_eq!(sides(&session), (1, 2));
        assert_eq!(session.layout().unwrap().active, Side::Right);
        assert_eq!(session.is_paired(), Some(true));
        session.close();
        // A photo outside the last pair opens as usual.
        session.open_on_view(&[1, 2, 3, 4], 3, 0.0).unwrap();
        assert_eq!(sides(&session), (3, 4));
        session.close();
        // A library switch forgets the last pair.
        session.open_on_view(&[1, 2, 3, 4], 3, 0.0).unwrap();
        session.library_switched();
        session.open_on_view(&[1, 2, 3, 4], 4, 0.0).unwrap();
        assert_eq!(sides(&session), (4, 3), "not the pair (3, 4) shown before");
    }

    const INSPECTED: PaneView = PaneView {
        zoom: Zoom::OneToOne,
        center: (0.25, 0.75),
    };

    /// Pinned on 1 with the inspected view synced, stepped to candidate 3:
    /// the candidate pane is loading and the view waits for it.
    fn inspecting_while_the_candidate_loads() -> CompareSession {
        let mut session = opened(&[1, 2, 3], None);
        session.set_view(Pane::Reference, INSPECTED);
        session.step_candidate(1);
        session.load_started(Pane::Candidate);
        session
    }

    #[test]
    fn a_ready_pane_takes_the_view_waiting_for_it_once() {
        let mut session = inspecting_while_the_candidate_loads();
        assert!(session.is_loading(Pane::Candidate));
        assert_eq!(session.pane_ready(Pane::Candidate), Some(INSPECTED));
        assert!(!session.is_loading(Pane::Candidate));
        assert_eq!(session.pane_ready(Pane::Candidate), None, "only once");
        // A pane that is not loading has nothing waiting.
        assert_eq!(session.pane_ready(Pane::Reference), None);
        // A new photo at Fit needs nothing: its load already shows Fit.
        let mut session = opened(&[1, 2, 3], None);
        session.load_started(Pane::Candidate);
        assert_eq!(session.pane_ready(Pane::Candidate), None);
    }

    #[test]
    fn a_waiting_view_never_lands_on_a_pane_that_moved_on() {
        // The candidate steps again before its load is ready.
        let mut session = inspecting_while_the_candidate_loads();
        session.step_candidate(-1);
        assert!(!session.is_loading(Pane::Candidate));
        assert_eq!(session.pane_ready(Pane::Candidate), None);
        // Pinning the loading side swaps the roles: neither pane's load is
        // the one that was waiting.
        let mut session = inspecting_while_the_candidate_loads();
        session.pin(Pane::Candidate);
        assert_eq!(session.pane_ready(Pane::Candidate), None);
        assert_eq!(session.pane_ready(Pane::Reference), None);
        // The user's own command (slider, 1:1) wins over the waiting view.
        let mut session = inspecting_while_the_candidate_loads();
        session.take_over(Pane::Candidate);
        assert!(!session.is_loading(Pane::Candidate));
        assert_eq!(session.pane_ready(Pane::Candidate), None);
    }

    #[test]
    fn only_the_users_own_zoom_and_pan_count() {
        let fit_at = |center| PaneView {
            zoom: Zoom::Fit,
            center,
        };
        let mut session = inspecting_while_the_candidate_loads();
        session.set_active(Pane::Candidate);
        // The load lays its photo out at Fit: not a view the user chose.
        let report = session.view_reported(Pane::Candidate, fit_at((0.5, 0.5)), ViewReport::Zoomed);
        assert_eq!(report, None);
        assert!(session.is_loading(Pane::Candidate), "the view still waits");
        // Nor is a loading pane's pan.
        let report = session.view_reported(Pane::Candidate, fit_at((0.4, 0.5)), ViewReport::Panned);
        assert_eq!(report, None);
        // Any other zoom is the user's and wins over the waiting view.
        let zoomed = PaneView {
            zoom: Zoom::Scale(2.0),
            center: (0.5, 0.5),
        };
        assert!(session
            .view_reported(Pane::Candidate, zoomed, ViewReport::Zoomed)
            .is_some());
        assert!(!session.is_loading(Pane::Candidate));
        assert_eq!(session.view(Pane::Candidate), Some(zoomed));
        // Only the active pane's pan counts.
        let panned = PaneView {
            center: (0.1, 0.1),
            ..INSPECTED
        };
        assert_eq!(
            session.view_reported(Pane::Reference, panned, ViewReport::Panned),
            None
        );
        assert_eq!(session.view(Pane::Candidate), Some(zoomed));
    }

    #[test]
    fn a_synced_pane_follows_a_zoom_at_the_pointer_and_a_pan_by_its_view() {
        let scaled = PaneView {
            zoom: Zoom::Scale(2.0),
            center: (0.5, 0.5),
        };
        let panned = PaneView {
            center: (0.3, 0.6),
            ..scaled
        };
        // Pinned: the other pane follows.
        let mut session = opened(&[1, 2, 3], None);
        session.set_active(Pane::Candidate);
        assert_eq!(
            session.view_reported(Pane::Candidate, scaled, ViewReport::Zoomed),
            Some(vec![ViewCommand::ZoomAtPointer {
                pane: Pane::Reference,
                zoom: Zoom::Scale(2.0),
            }])
        );
        let commands = session
            .view_reported(Pane::Candidate, panned, ViewReport::Panned)
            .unwrap();
        let [ViewCommand::Apply { pane, view, ticket }] = commands[..] else {
            panic!("one Apply expected, got {commands:?}");
        };
        assert_eq!((pane, view), (Pane::Reference, panned));
        assert!(session.is_current(ticket));
        // The queued re-centre is dropped once that pane shows another
        // photo (or its pixels change).
        session.photo_changed(1);
        assert!(!session.is_current(ticket));
        // Browsing pairs with Sync off, each pane zooms alone.
        let mut session = CompareSession::default();
        session.open(&[1, 2, 3], None, 0.0).unwrap();
        assert_eq!(
            session.view_reported(Pane::Reference, scaled, ViewReport::Zoomed),
            Some(vec![])
        );
        assert_eq!(session.view(Pane::Candidate), Some(PaneView::FIT));
    }

    #[test]
    fn a_synced_zoom_means_the_same_magnification_in_photos_of_different_sizes() {
        // A 1200x700 landscape fits at 0.517 of its pixels, a 600x900
        // portrait beside it at 0.89. Zooming the landscape to 0.58 of its
        // pixels is 1.12 times its Fit; the portrait follows to 1.12 times
        // its own Fit (0.997 of its pixels), not to 0.58 (below its Fit).
        let zoom = Zoom::from_native(0.58, 0.517);
        let Zoom::Scale(times_fit) = zoom else {
            panic!("a manual zoom: {zoom:?}");
        };
        assert!((times_fit - 1.1219).abs() < 1e-3, "{times_fit}");
        let native = zoom.native(0.89).unwrap();
        assert!((native - 0.9985).abs() < 1e-3, "{native}");
        // Fit and 1:1 are the same in every photo.
        assert_eq!(Zoom::from_native(0.0, 0.517), Zoom::Fit);
        assert_eq!(Zoom::Fit.native(0.89), Some(0.0));
        assert_eq!(Zoom::OneToOne.native(0.89), None, "1:1 has its own path");
        // No layout yet (fit unknown): keep the native value as it is.
        assert_eq!(Zoom::from_native(0.58, 0.0), Zoom::Scale(0.58));
    }

    #[test]
    fn a_double_click_zooms_only_with_the_sync_toggle_on() {
        let mut session = CompareSession::default();
        assert!(!session.double_click_zooms(), "closed");
        session.open(&[1, 2, 3], None, 0.0).unwrap();
        assert!(!session.double_click_zooms(), "Sync starts off");
        session.set_sync_unpinned(true);
        assert!(session.double_click_zooms(), "Sync on: both zoom");
        session.set_sync_unpinned(false);
        assert!(!session.double_click_zooms());
        // Pinned, the Sync toggle still decides (owner, 2026-12-05).
        session.pin(Pane::Reference);
        assert!(!session.double_click_zooms(), "pinned, Sync off");
        session.set_sync_unpinned(true);
        assert!(session.double_click_zooms(), "pinned, Sync on");
    }

    #[test]
    fn escape_steps_back_from_a_zoom_then_one_photo_then_closes() {
        let zoomed = PaneView {
            zoom: Zoom::OneToOne,
            center: (0.3, 0.3),
        };
        let mut session = CompareSession::default();
        assert_eq!(session.back(), Back::Close, "closed: nothing to step back");
        session.open(&[1, 2, 3], None, 0.0).unwrap();
        // Shown alone and zoomed: Fit first, then the pair, then close.
        session.toggle_solo(Pane::Candidate);
        session.set_view(Pane::Candidate, zoomed);
        assert_eq!(session.back(), Back::Fit(vec![Pane::Candidate]));
        assert_eq!(session.view(Pane::Candidate), Some(PaneView::FIT));
        assert_eq!(session.back(), Back::Pair(Reload::NONE));
        assert_eq!(session.solo(), None);
        assert_eq!(session.back(), Back::Close);
        assert!(session.is_open(), "the adapter closes, with its return");
        // Synced: both zoomed panes go back to Fit together.
        session.set_sync_unpinned(true);
        session.set_view(Pane::Reference, zoomed);
        assert_eq!(
            session.back(),
            Back::Fit(vec![Pane::Reference, Pane::Candidate])
        );
        // A view still waiting for a load is dropped too.
        let mut session = inspecting_while_the_candidate_loads();
        assert_eq!(
            session.back(),
            Back::Fit(vec![Pane::Reference, Pane::Candidate])
        );
        assert!(!session.is_loading(Pane::Candidate));
        assert_eq!(session.pane_ready(Pane::Candidate), None);
    }

    /// The Original button shows the active photo both ways, synced, and
    /// comes back to the same pair, its views and its pin.
    #[test]
    fn original_beside_edited_shows_one_photo_and_returns_to_the_pair() {
        let mut session = opened(&[1, 2, 3], Some(1));
        session.unpin();
        session.set_active(Pane::Candidate);
        let zoomed = PaneView {
            zoom: Zoom::Scale(2.0),
            center: (0.3, 0.6),
        };
        session.set_view(Pane::Candidate, zoomed);
        let pair = session.layout().unwrap();
        let stale = session.ticket(Pane::Reference).unwrap();

        assert_eq!(session.toggle_original(), Reload::BOTH);
        assert!(!session.is_current(stale));
        let layout = session.layout().unwrap();
        assert!(layout.original && !layout.pinned);
        assert_eq!(layout.sides.map(|side| side.photo), [2, 2]);
        assert_eq!(layout.sides.map(|side| side.role), ["Original", "Edited"]);
        assert_eq!(layout.position, "2 of 3");
        assert_eq!(
            layout.sides.map(|side| session.version(side.pane)),
            [Version::Original, Version::Edited]
        );
        assert_eq!(session.view(Pane::Reference), Some(zoomed), "same place");
        assert_eq!(session.sync(), Some(true));
        assert!(session.double_click_zooms());
        assert_eq!(session.toggle_solo(Pane::Reference), Reload::NONE);
        assert!(!session.pin(Pane::Candidate));

        assert_eq!(session.toggle_original(), Reload::BOTH);
        assert_eq!(session.layout().unwrap(), pair);
        assert_eq!(session.view(Pane::Reference), Some(PaneView::FIT));
        assert_eq!(session.view(Pane::Candidate), Some(zoomed));
    }

    #[test]
    fn original_beside_edited_steps_one_photo_and_escape_leaves_it() {
        // Pinned on the right side, one photo alone: the left stays original.
        let mut session = opened(&[1, 2, 3], Some(1));
        session.pin(Pane::Candidate);
        session.toggle_solo(Pane::Reference);
        let alone = session.layout().unwrap();
        session.toggle_original();
        assert_eq!(
            session.layout().unwrap().sides.map(|side| side.role),
            ["Original", "Edited"]
        );
        assert_eq!(session.promote(), Reload::NONE);

        assert_eq!(session.step_candidate(1), Reload::BOTH);
        assert_eq!(session.photo(Pane::Reference), Some(3));
        assert_eq!(session.step_candidate(1), Reload::NONE, "the last photo");
        assert_eq!(session.photo_changed(3), Reload::BOTH);
        assert_eq!(session.photo_changed(1), Reload::NONE);

        session.set_view(
            Pane::Reference,
            PaneView {
                zoom: Zoom::OneToOne,
                center: (0.5, 0.5),
            },
        );
        assert!(matches!(session.back(), Back::Fit(_)), "zoom first");
        assert_eq!(
            session.back(),
            Back::Pair(Reload::pane(Pane::Reference)),
            "only the photo shown alone loads"
        );
        assert_eq!(session.layout().unwrap(), alone);
        assert_eq!(session.toggle_solo(Pane::Reference), Reload::CANDIDATE);
    }

    #[test]
    fn removals_keep_original_beside_edited_unless_it_is_its_photo() {
        let mut session = opened(&[1, 2, 3, 4], Some(1));
        session.toggle_original();
        session.load_started(Pane::Reference);
        assert_eq!(session.photo_removed(2), Removal::Reload(Reload::NONE));
        assert!(session.shows_original() && session.is_loading(Pane::Reference));
        assert_eq!(session.photo(Pane::Candidate), Some(1));

        assert_eq!(session.photo_removed(1), Removal::Reload(Reload::BOTH));
        assert!(!session.shows_original());
        assert_eq!(shown(&session), (3, 4));

        session.toggle_original();
        assert!(matches!(session.photo_removed(4), Removal::Closed(_)));
    }
}
