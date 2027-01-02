//! Window keyboard dispatch (candidate 23): which command a key press means,
//! decided from plain inputs. The window's one capture-phase key controller
//! (`shortcuts.rs`) asks [`key_command`] and carries the command out.
//!
//! The rules, in order: the editor's Escape, then a photo context menu's;
//! typing in a text field keeps every other key except Escape, F11 and (in
//! an empty search field) Space; then the viewer or Compare, Immersive Mode
//! and the date browser; then the gallery's browse, selection and rating
//! keys.
//! A shortcut held with Ctrl, Alt, Super or Meta is a different shortcut:
//! only Escape, F11, the gallery's Ctrl keys and Undo/Redo accept modifiers.
//! PIC's own commands are Shift with one letter (issue #316): a plain letter,
//! digit or symbol belongs to search and ratings. Every shortcut is listed
//! for the user in `settings/shortcuts.rs`.

use std::rc::Rc;

use gtk4::gdk::{Key, ModifierType};

use super::front_surface::Front;
use crate::right_click_menu::{menu_key, MenuKey};

/// Whether keyboard focus is in a text field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Typing {
    No,
    /// An entry or text view that takes typed text.
    Text,
    /// An empty search field: Space still opens the selected photo.
    EmptySearch,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct KeyContext {
    pub(super) front: Front,
    pub(super) typing: Typing,
    /// The photo editor's session is open (its Escape and Space handlers
    /// are installed).
    pub(super) editor_open: bool,
    /// The viewer shows a video.
    pub(super) video: bool,
    pub(super) context_menu_open: bool,
    pub(super) immersive: bool,
    /// The search field's suggestion list is shown.
    pub(super) search_suggestions_shown: bool,
    /// The search field holds a query (the gallery shows its results).
    pub(super) search_active: bool,
    /// Several gallery photos are selected (photos ticked for a collage do
    /// not count: Escape must not drop them).
    pub(super) several_selected: bool,
    /// Focus is inside the gallery's grid (it moves its own focus with
    /// plain arrows).
    pub(super) focus_in_gallery: bool,
    /// Focus is inside the sidebar (it moves between its rows with plain
    /// arrows).
    pub(super) focus_in_sidebar: bool,
    /// Help (the Library home's getting-started guide) is showing.
    pub(super) help_open: bool,
    /// The gallery shows an album, with no dialog over it.
    pub(super) album_open: bool,
    /// A dialog or menu is open over the window: the photo actions (Edit,
    /// Export, Print, Favourite, Settings) wait until it closes.
    pub(super) overlay_open: bool,
    /// Text is selected in the focused label: Ctrl+C copies that text.
    pub(super) text_selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyCommand {
    /// Not a window shortcut: let the focused widget have it.
    Pass,
    /// Swallow the key, doing nothing.
    Consume,
    EditorEscape,
    DismissContextMenu,
    /// Up, Down, Home, End or Enter in the open context menu.
    ContextMenu(MenuKey),
    CloseViewer,
    /// Open Compare Mode on the gallery selection.
    OpenCompare,
    /// Leave Compare Mode, back to the gallery as it was.
    CloseCompare,
    /// Escape, Backspace or mouse Back in Compare: step back one layer (a
    /// zoom to Fit, one photo alone to the pair), then close.
    CompareBack,
    /// -1 previous candidate, +1 next.
    CompareCandidate(i32),
    /// The candidate becomes the reference.
    ComparePromote,
    /// The Sync toggle: zoom and pan both panes while browsing pairs.
    CompareToggleSync,
    /// Make the other pane active.
    CompareSwitchPane,
    /// Clear the search field, wherever focus is (issue #268).
    ClearSearch,
    LeaveImmersive,
    /// Close Help, back to the view it was opened from.
    CloseHelp,
    /// Mouse Back in an open album: up to the Albums page.
    AlbumsHome,
    /// Ctrl+Z over the collage.
    CollageUndo,
    /// Ctrl+Y over the collage.
    CollageRedo,
    /// Ctrl+Z in the photo editor.
    EditorUndo,
    /// Ctrl+Y in the photo editor.
    EditorRedo,
    /// Shift+X in the photo editor: its own Export.
    EditorExport,
    /// Shift+E in the photo editor: save the edits and close it. (Close and
    /// the bar's Edit button drop them.)
    EditorDone,
    /// Open the photo editor.
    EditPhoto,
    ExportPhotos,
    PrintPhotos,
    ToggleFavorite,
    /// Copy Edits and Paste Edits of the photo menu.
    CopyEdits,
    PasteEdits,
    OpenSettings,
    /// Step the date browser back; passes the key on when it cannot.
    DateBrowserBack,
    /// Return the date browser to the level its Back left (mouse Forward);
    /// passes the button on when there is none.
    DateBrowserForward,
    ToggleImmersive,
    /// Show or hide the photostrip of the viewer and Compare.
    TogglePhotostrip,
    ToggleFullscreen,
    /// -1 previous photo, +1 next.
    ViewerPhoto(i32),
    /// -1 previous collection, +1 next.
    ViewerCollection(i32),
    /// The editor's Space (Fit / 1:1).
    EditorSpace,
    ViewerToggleOneToOne,
    /// Play or pause the viewer's video.
    ViewerPlayPause,
    OpenSelected,
    /// A gallery browse key (arrows, Page Up/Down, Home/End, with Ctrl for
    /// Home/End/Up/Down); passes the key on when the gallery cannot move.
    GalleryBrowse {
        control: bool,
    },
    SelectAll,
    ClearSelection,
    /// 0 clears the rating, 1-5 set it.
    SetRating(u8),
}

/// The gallery's side of the window keys, filled in once the gallery
/// exists (the key controller is installed before it, to run first).
#[derive(Clone)]
pub(super) struct GalleryKeys {
    /// Whether focus is inside the gallery's grid.
    pub(super) focus_in_gallery: Rc<dyn Fn() -> bool>,
    /// Whether several photos are selected, outside picking for a collage.
    pub(super) several_selected: Rc<dyn Fn() -> bool>,
    /// Carry out a gallery command for `key`; false when nothing moved, so
    /// the key goes on to the focused widget.
    pub(super) run: Rc<dyn Fn(KeyCommand, Key) -> bool>,
    /// Page Up or Page Down went up again.
    pub(super) page_released: Rc<dyn Fn()>,
}

fn held(mods: ModifierType) -> (bool, bool, bool) {
    let control = mods.contains(ModifierType::CONTROL_MASK);
    let other = mods
        .intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK | ModifierType::META_MASK);
    let shift = mods.contains(ModifierType::SHIFT_MASK);
    (control, other, shift)
}

/// The mouse's Back button (X1, GDK button 8).
pub(super) const MOUSE_BACK: u32 = 8;
/// The mouse's Forward button (X2, GDK button 9).
pub(super) const MOUSE_FORWARD: u32 = 9;

/// What a mouse button press means to the window (issue #275). Back is
/// Escape everywhere: one press closes one layer (editor, context menu,
/// viewer, a selection of several photos, search, Immersive Mode, then the
/// date browser's levels), so the
/// two can never disagree. Only when none is left does Back go further: from
/// an open album to the Albums page, where Escape stays. Forward retraces the date browser's Back over
/// the gallery or the date overview; nothing else has a forward step.
pub(super) fn mouse_command(button: u32, context: &KeyContext) -> KeyCommand {
    match button {
        MOUSE_BACK => match key_command(Key::Escape, ModifierType::empty(), context) {
            KeyCommand::DateBrowserBack
                if context.album_open
                    && context.front == Front::Gallery
                    && !context.search_active =>
            {
                KeyCommand::AlbumsHome
            }
            command => command,
        },
        MOUSE_FORWARD
            if !context.editor_open
                && !context.context_menu_open
                && matches!(context.front, Front::Gallery | Front::DateOverview) =>
        {
            KeyCommand::DateBrowserForward
        }
        _ => KeyCommand::Pass,
    }
}

pub(super) fn key_command(key: Key, mods: ModifierType, context: &KeyContext) -> KeyCommand {
    use KeyCommand::*;
    let (control, other, shift) = held(mods);
    // Without Ctrl, Alt, Super or Meta; Shift may be held.
    let plain = !control && !other;
    let viewer = context.front == Front::Lightbox;
    let compare = context.front == Front::Compare;
    let gallery = matches!(context.front, Front::Gallery | Front::DateOverview);

    // The editor may leave focus in the InfoBar, outside its own key
    // controller, so its Escape comes first; then a context menu, so one
    // Escape closes one layer.
    if key == Key::Escape && context.editor_open {
        return EditorEscape;
    }
    if key == Key::Escape && context.context_menu_open {
        return DismissContextMenu;
    }
    if context.context_menu_open && !control && !other {
        if let Some(key) = menu_key(key) {
            return ContextMenu(key);
        }
    }

    let typing_keeps_key = match context.typing {
        Typing::No => false,
        Typing::Text => !matches!(key, Key::F11 | Key::Escape),
        Typing::EmptySearch => !matches!(key, Key::F11 | Key::Escape | Key::space),
    };
    if typing_keeps_key {
        return Pass;
    }

    // Undo and Redo in the collage and the photo editor. A focused text field
    // (a custom ratio, a caption) keeps its own, above.
    if control && !other && !shift {
        let editing = context.front == Front::Editor && context.editor_open;
        match key {
            Key::z | Key::Z if context.front == Front::Collage => return CollageUndo,
            Key::y | Key::Y if context.front == Front::Collage => return CollageRedo,
            Key::z | Key::Z if editing => return EditorUndo,
            Key::y | Key::Y if editing => return EditorRedo,
            _ => {}
        }
    }

    let back = key == Key::Escape || (key == Key::BackSpace && plain);
    if back && viewer {
        return CloseViewer;
    }
    if back && compare {
        return CompareBack;
    }
    // A selection of several photos goes before the view it was made in
    // (issue #330). A dialog or menu over the gallery closes first.
    if key == Key::Escape
        && context.several_selected
        && context.front == Front::Gallery
        && context.typing != Typing::Text
        && !context.overlay_open
    {
        return ClearSelection;
    }
    // An active search is the next layer: after a click on a result tile
    // focus has left the search field, whose own Escape no longer applies.
    // A focused text field (the search field included) keeps its Escape.
    if key == Key::Escape && context.search_active && context.typing == Typing::No {
        return ClearSearch;
    }
    if key == Key::Escape && context.immersive {
        return LeaveImmersive;
    }
    if back && context.help_open {
        return CloseHelp;
    }
    if back {
        return DateBrowserBack;
    }
    if matches!(key, Key::i | Key::I) && plain && shift {
        return ToggleImmersive;
    }
    if key == Key::F11 {
        return ToggleFullscreen;
    }

    if viewer {
        let photo = match key {
            Key::Left => Some(ViewerPhoto(-1)),
            Key::Right => Some(ViewerPhoto(1)),
            Key::Up => Some(ViewerCollection(-1)),
            Key::Down => Some(ViewerCollection(1)),
            _ => None,
        };
        if let Some(command) = photo {
            // Search suggestions own Up/Down while shown, even over the
            // viewer.
            if matches!(key, Key::Up | Key::Down) && context.search_suggestions_shown {
                return Pass;
            }
            // Consumed, not passed: an arrow the viewer does not use must not
            // move the focus.
            return if plain { command } else { Consume };
        }
    }

    if compare && matches!(key, Key::Left | Key::Right | Key::Up | Key::Down) {
        if !plain || matches!(key, Key::Up | Key::Down) {
            // Compare never changes collection, and a modified arrow is a
            // different shortcut; neither may reach the panes' own keys.
            return Consume;
        }
        return CompareCandidate(if key == Key::Left { -1 } else { 1 });
    }

    if key == Key::space {
        if !plain {
            return Pass;
        }
        return if context.editor_open && context.front == Front::Editor {
            EditorSpace
        } else if viewer && context.video {
            ViewerPlayPause
        } else if viewer || compare || context.front == Front::Collage {
            ViewerToggleOneToOne
        } else {
            OpenSelected
        };
    }

    // The gallery's keys never apply while typing.
    if context.typing != Typing::No {
        return Pass;
    }

    if gallery && !other && !shift {
        let arrow = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down);
        let browse = if control {
            matches!(key, Key::Home | Key::End | Key::Up | Key::Down)
        } else {
            arrow || matches!(key, Key::Page_Up | Key::Page_Down | Key::Home | Key::End)
        };
        // Plain arrows inside the grid move the grid's own focus, and inside
        // the sidebar they move between its rows.
        let own_arrows = context.focus_in_gallery || context.focus_in_sidebar;
        if browse && (!arrow || !own_arrows || control) {
            return GalleryBrowse { control };
        }
    }

    if compare && plain && shift {
        match key {
            Key::w | Key::W => return ComparePromote,
            Key::l | Key::L => return CompareToggleSync,
            Key::a | Key::A => return CompareSwitchPane,
            _ => {}
        }
    }

    // Shift+C opens Compare from the gallery or on the viewer's photo, and
    // closes it again. Plain C is left alone: it clashed with typing a
    // search.
    if plain && shift && matches!(key, Key::c | Key::C) {
        match context.front {
            Front::Gallery | Front::Lightbox => return OpenCompare,
            Front::Compare => return CloseCompare,
            _ => {}
        }
    }

    // Shift, like Compare: plain T is left for typing a search.
    let editor = context.front == Front::Editor;
    if (viewer || compare || editor) && plain && shift && matches!(key, Key::t | Key::T) {
        return TogglePhotostrip;
    }

    // The photo actions, on the photo or selection the bottom bar shows.
    if plain && shift && !context.overlay_open {
        let photos = context.front == Front::Gallery || viewer || compare;
        match key {
            Key::s | Key::S => return OpenSettings,
            Key::e | Key::E if photos => return EditPhoto,
            Key::e | Key::E if editor => return EditorDone,
            Key::x | Key::X if photos => return ExportPhotos,
            Key::x | Key::X if editor => return EditorExport,
            Key::p | Key::P if photos => return PrintPhotos,
            Key::f | Key::F if photos || editor => return ToggleFavorite,
            _ => {}
        }
    }
    if control && !other && !shift && !context.overlay_open {
        let photos = context.front == Front::Gallery || viewer || compare;
        match key {
            Key::c | Key::C if photos && !context.text_selected => return CopyEdits,
            Key::v | Key::V if photos => return PasteEdits,
            _ => {}
        }
    }

    if control && !other && matches!(key, Key::a | Key::A) {
        return if gallery { SelectAll } else { Pass };
    }
    if control && !other && matches!(key, Key::d | Key::D) {
        return if gallery { ClearSelection } else { Pass };
    }

    // Bare digits are reserved outside text fields, so a year such as 2026
    // cannot start type-to-search: 0-5 rate the current photos, 6-9 do
    // nothing.
    if plain {
        if let Some(digit) = key.to_unicode().and_then(|c| c.to_digit(10)) {
            return if digit <= 5 && (gallery || viewer || compare || editor) {
                SetRating(digit as u8)
            } else {
                Consume
            };
        }
    }
    Pass
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCommand::*;

    const NONE: ModifierType = ModifierType::empty();
    const CTRL: ModifierType = ModifierType::CONTROL_MASK;
    const ALT: ModifierType = ModifierType::ALT_MASK;
    const SHIFT: ModifierType = ModifierType::SHIFT_MASK;
    const SUPER: ModifierType = ModifierType::SUPER_MASK;

    fn on(front: Front) -> KeyContext {
        KeyContext {
            front,
            typing: Typing::No,
            editor_open: false,
            video: false,
            context_menu_open: false,
            immersive: false,
            search_suggestions_shown: false,
            search_active: false,
            several_selected: false,
            focus_in_gallery: false,
            focus_in_sidebar: false,
            help_open: false,
            album_open: false,
            overlay_open: false,
            text_selected: false,
        }
    }

    #[test]
    fn collage_undo_and_redo_keys() {
        const CTRL: ModifierType = ModifierType::CONTROL_MASK;
        const SHIFT: ModifierType = ModifierType::SHIFT_MASK;
        let collage = on(Front::Collage);
        assert_eq!(key_command(Key::z, CTRL, &collage), KeyCommand::CollageUndo);
        assert_eq!(
            key_command(Key::Z, CTRL | SHIFT, &collage),
            KeyCommand::Pass,
            "one modifier only"
        );
        assert_eq!(key_command(Key::y, CTRL, &collage), KeyCommand::CollageRedo);
        assert_eq!(
            key_command(Key::z, ModifierType::empty(), &collage),
            KeyCommand::Pass
        );
        // Typing a custom ratio keeps the field's own undo.
        let typing = KeyContext {
            typing: Typing::Text,
            ..collage
        };
        assert_eq!(key_command(Key::z, CTRL, &typing), KeyCommand::Pass);
        // Not the collage's keys anywhere else.
        assert_ne!(
            key_command(Key::z, CTRL, &on(Front::Gallery)),
            KeyCommand::CollageUndo
        );
    }

    #[test]
    fn escape_and_mouse_back_close_help() {
        let help = KeyContext {
            help_open: true,
            ..on(Front::Gallery)
        };
        assert_eq!(
            key_command(Key::Escape, ModifierType::empty(), &help),
            KeyCommand::CloseHelp
        );
        assert_eq!(mouse_command(MOUSE_BACK, &help), KeyCommand::CloseHelp);
        let typing = KeyContext {
            typing: Typing::Text,
            ..help
        };
        assert_eq!(
            key_command(Key::BackSpace, ModifierType::empty(), &typing),
            KeyCommand::Pass,
            "Backspace in a text field stays text editing"
        );
    }

    #[test]
    fn mouse_back_leaves_an_album_for_the_albums_page_after_every_layer() {
        let album = |front| KeyContext {
            album_open: true,
            ..on(front)
        };
        let back = |context: &KeyContext| mouse_command(MOUSE_BACK, context);
        assert_eq!(back(&album(Front::Gallery)), AlbumsHome);
        // Open layers close first.
        assert_eq!(back(&album(Front::Lightbox)), CloseViewer);
        let mut layer = album(Front::Gallery);
        layer.context_menu_open = true;
        assert_eq!(back(&layer), DismissContextMenu);
        let mut layer = album(Front::Gallery);
        layer.search_active = true;
        assert_eq!(back(&layer), ClearSearch);
        layer.typing = Typing::Text;
        assert_ne!(back(&layer), AlbumsHome);
        let mut layer = album(Front::Gallery);
        layer.immersive = true;
        assert_eq!(back(&layer), LeaveImmersive);
        // Escape never leaves the album, nor does Back leave other pages.
        assert_ne!(
            key_command(Key::Escape, NONE, &album(Front::Gallery)),
            AlbumsHome
        );
        assert_ne!(back(&album(Front::Collage)), AlbumsHome);
        assert_ne!(back(&on(Front::Gallery)), AlbumsHome);
    }

    /// Issue #330: Escape and mouse Back drop a selection of several photos
    /// before they leave the search, Immersive Mode or the album around it.
    #[test]
    fn escape_and_mouse_back_clear_a_selection_of_several_photos() {
        let selected = KeyContext {
            several_selected: true,
            search_active: true,
            immersive: true,
            album_open: true,
            ..on(Front::Gallery)
        };
        let dialog = KeyContext {
            overlay_open: true,
            ..selected
        };
        let menu = KeyContext {
            context_menu_open: true,
            ..dialog
        };
        let typing = KeyContext {
            typing: Typing::Text,
            ..selected
        };
        let empty_search = KeyContext {
            typing: Typing::EmptySearch,
            search_active: false,
            ..selected
        };
        let viewer = KeyContext {
            front: Front::Lightbox,
            ..selected
        };
        for (case, context, clears) in [
            ("the gallery", selected, true),
            ("an empty search field with focus", empty_search, true),
            ("a dialog", dialog, false),
            ("a context menu", menu, false),
            ("a text field", typing, false),
            ("the viewer", viewer, false),
        ] {
            let escape = key_command(Key::Escape, NONE, &context);
            assert_eq!(escape == ClearSelection, clears, "Escape: {case}");
            assert_eq!(mouse_command(MOUSE_BACK, &context), escape, "Back: {case}");
        }
        assert_ne!(
            key_command(Key::BackSpace, NONE, &selected),
            ClearSelection,
            "Backspace leaves the selection"
        );
    }

    #[test]
    fn mouse_back_is_escape_and_forward_only_steps_the_date_browser() {
        let editor = KeyContext {
            editor_open: true,
            ..on(Front::Editor)
        };
        let menu = KeyContext {
            context_menu_open: true,
            ..on(Front::Gallery)
        };
        let searching = KeyContext {
            search_active: true,
            ..on(Front::Gallery)
        };
        let immersive = KeyContext {
            immersive: true,
            ..on(Front::Gallery)
        };
        let typing = KeyContext {
            typing: Typing::Text,
            ..on(Front::Gallery)
        };
        // Back: every layer, in Escape's order.
        for (case, context) in [
            ("editor", editor),
            ("context menu", menu),
            ("viewer", on(Front::Lightbox)),
            ("search", searching),
            ("Immersive Mode", immersive),
            ("date overview", on(Front::DateOverview)),
            ("gallery", on(Front::Gallery)),
            ("typing", typing),
            ("Albums", on(Front::Albums)),
            ("Collage", on(Front::Collage)),
            ("Library", on(Front::LibraryHome)),
        ] {
            assert_eq!(
                mouse_command(MOUSE_BACK, &context),
                key_command(Key::Escape, NONE, &context),
                "Back is Escape over the {case}"
            );
        }
        assert_eq!(mouse_command(MOUSE_BACK, &editor), EditorEscape);
        assert_eq!(mouse_command(MOUSE_BACK, &on(Front::Lightbox)), CloseViewer);
        assert_eq!(
            mouse_command(MOUSE_BACK, &on(Front::DateOverview)),
            DateBrowserBack
        );
        // Forward: only the date browser has a forward step.
        for (case, context, command) in [
            ("gallery", on(Front::Gallery), DateBrowserForward),
            ("date overview", on(Front::DateOverview), DateBrowserForward),
            ("viewer", on(Front::Lightbox), Pass),
            ("editor", editor, Pass),
            ("context menu", menu, Pass),
            ("Albums", on(Front::Albums), Pass),
            ("Collage", on(Front::Collage), Pass),
        ] {
            assert_eq!(
                mouse_command(MOUSE_FORWARD, &context),
                command,
                "Forward over the {case}"
            );
        }
        for button in [1, 2, 3] {
            assert_eq!(
                mouse_command(button, &on(Front::Gallery)),
                Pass,
                "button {button}"
            );
        }
    }

    /// Compare Mode (candidate 38): Escape and Backspace close it after the
    /// editor and a context menu, like the viewer; Left/Right step the
    /// candidate, Up/Down do nothing (Compare never changes collection);
    /// Space is the 1:1 toggle and digits rate the active pane's photo, as
    /// in the viewer. Shift+W swaps, Shift+L toggles sync, Shift+A switches the
    /// active pane; the plain letters do nothing.
    /// Tab is left to GTK's focus navigation.
    #[test]
    fn compare_keys() {
        let compare = on(Front::Compare);
        let menu = KeyContext {
            context_menu_open: true,
            ..compare
        };
        let typing = KeyContext {
            typing: Typing::Text,
            ..compare
        };
        let searching = KeyContext {
            search_active: true,
            ..compare
        };
        check(&[
            (
                "Escape steps back in Compare",
                Key::Escape,
                NONE,
                compare,
                CompareBack,
            ),
            ("before a search", Key::Escape, NONE, searching, CompareBack),
            ("Backspace too", Key::BackSpace, NONE, compare, CompareBack),
            (
                "a context menu first",
                Key::Escape,
                NONE,
                menu,
                DismissContextMenu,
            ),
            (
                "Left: previous candidate",
                Key::Left,
                NONE,
                compare,
                CompareCandidate(-1),
            ),
            (
                "Right: next candidate",
                Key::Right,
                NONE,
                compare,
                CompareCandidate(1),
            ),
            (
                "Up does not change collection",
                Key::Up,
                NONE,
                compare,
                Consume,
            ),
            ("Down neither", Key::Down, NONE, compare, Consume),
            ("Ctrl+Right is consumed", Key::Right, CTRL, compare, Consume),
            (
                "Space toggles 1:1",
                Key::space,
                NONE,
                compare,
                ViewerToggleOneToOne,
            ),
            ("digits rate", Key::_3, NONE, compare, SetRating(3)),
            ("0 clears", Key::_0, NONE, compare, SetRating(0)),
            ("Shift+W swaps", Key::W, SHIFT, compare, ComparePromote),
            ("plain w", Key::w, NONE, compare, Pass),
            (
                "Shift+L toggles sync",
                Key::L,
                SHIFT,
                compare,
                CompareToggleSync,
            ),
            ("plain l", Key::l, NONE, compare, Pass),
            (
                "Shift+A switches pane",
                Key::A,
                SHIFT,
                compare,
                CompareSwitchPane,
            ),
            ("plain a", Key::a, NONE, compare, Pass),
            ("Ctrl+A is not select all", Key::a, CTRL, compare, Pass),
            ("Tab stays GTK focus", Key::Tab, NONE, compare, Pass),
            ("typing keeps W", Key::W, SHIFT, typing, Pass),
            ("typing keeps Left", Key::Left, NONE, typing, Pass),
            (
                "a text field does not keep Escape",
                Key::Escape,
                NONE,
                typing,
                CompareBack,
            ),
            (
                "Shift+I toggles Immersive Mode",
                Key::I,
                SHIFT,
                compare,
                ToggleImmersive,
            ),
        ]);
        assert_eq!(mouse_command(MOUSE_BACK, &compare), CompareBack);
        assert_eq!(mouse_command(MOUSE_FORWARD, &compare), Pass);
        // The gallery's own keys never reach the gallery under Compare.
        check(&[
            ("no gallery browse", Key::Page_Down, NONE, compare, Pass),
            ("no select all", Key::a, CTRL, compare, Pass),
            ("no clear selection", Key::d, CTRL, compare, Pass),
            (
                "Shift+W in the gallery is not swap",
                Key::W,
                SHIFT,
                on(Front::Gallery),
                Pass,
            ),
        ]);
        // C opens Compare from the gallery's selection, not while typing,
        // not over the date overview (no selection on screen) or the viewer.
        check(&[
            (
                "Shift+C in the gallery",
                Key::C,
                SHIFT,
                on(Front::Gallery),
                OpenCompare,
            ),
            (
                "plain C is not Compare (search typing)",
                Key::c,
                NONE,
                on(Front::Gallery),
                Pass,
            ),
            (
                "Ctrl+Shift+C is not Compare",
                Key::C,
                CTRL | SHIFT,
                on(Front::Gallery),
                Pass,
            ),
            (
                "Ctrl+C copies the edits",
                Key::c,
                CTRL,
                on(Front::Gallery),
                CopyEdits,
            ),
            (
                "typing keeps Shift+C",
                Key::C,
                SHIFT,
                KeyContext {
                    typing: Typing::EmptySearch,
                    ..on(Front::Gallery)
                },
                Pass,
            ),
            (
                "not over the date overview",
                Key::C,
                SHIFT,
                on(Front::DateOverview),
                Pass,
            ),
            (
                "over the viewer, on its photo",
                Key::C,
                SHIFT,
                on(Front::Lightbox),
                OpenCompare,
            ),
            (
                "plain C over the viewer",
                Key::c,
                NONE,
                on(Front::Lightbox),
                Pass,
            ),
            (
                "Shift+C again closes Compare",
                Key::C,
                SHIFT,
                compare,
                CloseCompare,
            ),
            ("plain C in Compare", Key::c, NONE, compare, Pass),
            ("Ctrl+C in Compare too", Key::c, CTRL, compare, CopyEdits),
        ]);
    }

    fn check(cases: &[(&str, Key, ModifierType, KeyContext, KeyCommand)]) {
        for (case, key, mods, context, command) in cases {
            assert_eq!(key_command(*key, *mods, context), *command, "{case}");
        }
    }

    #[test]
    fn escape_closes_one_layer_at_a_time() {
        let editor = KeyContext {
            editor_open: true,
            context_menu_open: true,
            ..on(Front::Editor)
        };
        let menu_over_viewer = KeyContext {
            context_menu_open: true,
            ..on(Front::Lightbox)
        };
        let immersive_viewer = KeyContext {
            immersive: true,
            ..on(Front::Lightbox)
        };
        let immersive = KeyContext {
            immersive: true,
            ..on(Front::Gallery)
        };
        let typing_over_viewer = KeyContext {
            typing: Typing::Text,
            ..on(Front::Lightbox)
        };
        let searching = KeyContext {
            search_active: true,
            ..on(Front::Gallery)
        };
        let searching_immersive = KeyContext {
            immersive: true,
            ..searching
        };
        let searching_viewer = KeyContext {
            search_active: true,
            ..on(Front::Lightbox)
        };
        check(&[
            (
                "the viewer before a search",
                Key::Escape,
                NONE,
                searching_viewer,
                CloseViewer,
            ),
            ("then a search", Key::Escape, NONE, searching, ClearSearch),
            (
                "a search before Immersive Mode",
                Key::Escape,
                NONE,
                searching_immersive,
                ClearSearch,
            ),
            (
                "Backspace does not clear a search",
                Key::BackSpace,
                NONE,
                searching,
                DateBrowserBack,
            ),
            (
                "a focused text field keeps Escape",
                Key::Escape,
                NONE,
                KeyContext {
                    typing: Typing::Text,
                    ..searching
                },
                DateBrowserBack,
            ),
            ("editor first", Key::Escape, NONE, editor, EditorEscape),
            (
                "then a context menu",
                Key::Escape,
                NONE,
                menu_over_viewer,
                DismissContextMenu,
            ),
            (
                "Down moves in the menu, not to another collection",
                Key::Down,
                NONE,
                menu_over_viewer,
                ContextMenu(MenuKey::Move(crate::row_glide::KeyMove::Next)),
            ),
            (
                "Enter chooses its item",
                Key::Return,
                NONE,
                menu_over_viewer,
                ContextMenu(MenuKey::Choose),
            ),
            (
                "then the viewer",
                Key::Escape,
                NONE,
                immersive_viewer,
                CloseViewer,
            ),
            (
                "then Immersive Mode",
                Key::Escape,
                NONE,
                immersive,
                LeaveImmersive,
            ),
            (
                "then the date browser",
                Key::Escape,
                NONE,
                on(Front::DateOverview),
                DateBrowserBack,
            ),
            (
                "also on other pages",
                Key::Escape,
                NONE,
                on(Front::Albums),
                DateBrowserBack,
            ),
            (
                "Escape takes modifiers",
                Key::Escape,
                CTRL,
                on(Front::Lightbox),
                CloseViewer,
            ),
            (
                "typing does not keep Escape",
                Key::Escape,
                NONE,
                typing_over_viewer,
                CloseViewer,
            ),
            (
                "Backspace closes the viewer",
                Key::BackSpace,
                NONE,
                on(Front::Lightbox),
                CloseViewer,
            ),
            (
                "Backspace steps back",
                Key::BackSpace,
                NONE,
                on(Front::DateOverview),
                DateBrowserBack,
            ),
            (
                "Ctrl+Backspace is not back",
                Key::BackSpace,
                CTRL,
                on(Front::Lightbox),
                Pass,
            ),
            (
                "Alt+Backspace is not back",
                Key::BackSpace,
                ALT,
                on(Front::DateOverview),
                Pass,
            ),
            (
                "Backspace does not leave Immersive",
                Key::BackSpace,
                NONE,
                immersive,
                DateBrowserBack,
            ),
        ]);
    }

    #[test]
    fn typing_keeps_its_keys() {
        let text = KeyContext {
            typing: Typing::Text,
            ..on(Front::Gallery)
        };
        let empty_search = KeyContext {
            typing: Typing::EmptySearch,
            ..on(Front::Gallery)
        };
        let search_over_viewer = KeyContext {
            typing: Typing::Text,
            ..on(Front::Lightbox)
        };
        check(&[
            ("space in text", Key::space, NONE, text, Pass),
            ("i in text", Key::i, NONE, text, Pass),
            ("digit in text", Key::_2, NONE, text, Pass),
            ("Ctrl+A in text", Key::a, CTRL, text, Pass),
            ("arrows in text", Key::Left, NONE, text, Pass),
            (
                "arrows in text over the viewer",
                Key::Left,
                NONE,
                search_over_viewer,
                Pass,
            ),
            ("F11 in text", Key::F11, NONE, text, ToggleFullscreen),
            (
                "space in an empty search opens",
                Key::space,
                NONE,
                empty_search,
                OpenSelected,
            ),
            (
                "letters in an empty search",
                Key::i,
                NONE,
                empty_search,
                Pass,
            ),
            (
                "digits in an empty search",
                Key::_1,
                NONE,
                empty_search,
                Pass,
            ),
        ]);
    }

    /// Candidate 23's bug: viewer arrows took no account of modifiers, so
    /// Alt+Left changed the photo.
    #[test]
    fn viewer_keys_need_no_modifier() {
        let viewer = on(Front::Lightbox);
        let suggestions = KeyContext {
            search_suggestions_shown: true,
            ..viewer
        };
        check(&[
            ("Left", Key::Left, NONE, viewer, ViewerPhoto(-1)),
            ("Right", Key::Right, NONE, viewer, ViewerPhoto(1)),
            ("Up", Key::Up, NONE, viewer, ViewerCollection(-1)),
            ("Down", Key::Down, NONE, viewer, ViewerCollection(1)),
            ("Shift+Right", Key::Right, SHIFT, viewer, ViewerPhoto(1)),
            ("Alt+Left", Key::Left, ALT, viewer, Consume),
            ("Ctrl+Right", Key::Right, CTRL, viewer, Consume),
            ("Super+Up", Key::Up, SUPER, viewer, Consume),
            ("suggestions own Up", Key::Up, NONE, suggestions, Pass),
            (
                "suggestions leave Left",
                Key::Left,
                NONE,
                suggestions,
                ViewerPhoto(-1),
            ),
            (
                "Space toggles 1:1",
                Key::space,
                NONE,
                viewer,
                ViewerToggleOneToOne,
            ),
            (
                "Space plays a video",
                Key::space,
                NONE,
                KeyContext {
                    video: true,
                    ..viewer
                },
                ViewerPlayPause,
            ),
            ("Ctrl+Space is not Space", Key::space, CTRL, viewer, Pass),
            ("rating in the viewer", Key::_4, NONE, viewer, SetRating(4)),
            ("Alt+digit is not a rating", Key::_4, ALT, viewer, Pass),
        ]);
    }

    #[test]
    fn space_immersive_and_fullscreen() {
        let editor = KeyContext {
            editor_open: true,
            ..on(Front::Editor)
        };
        let editor_fading_out = KeyContext {
            editor_open: true,
            ..on(Front::Gallery)
        };
        check(&[
            (
                "Space opens the selection",
                Key::space,
                NONE,
                on(Front::Gallery),
                OpenSelected,
            ),
            ("Space in the editor", Key::space, NONE, editor, EditorSpace),
            (
                "Space in the collage",
                Key::space,
                NONE,
                on(Front::Collage),
                ViewerToggleOneToOne,
            ),
            (
                "editor not in front",
                Key::space,
                NONE,
                editor_fading_out,
                OpenSelected,
            ),
            (
                "Space on Albums",
                Key::space,
                NONE,
                on(Front::Albums),
                OpenSelected,
            ),
            (
                "plain i is a search",
                Key::i,
                NONE,
                on(Front::Gallery),
                Pass,
            ),
            (
                "Shift+I",
                Key::I,
                SHIFT,
                on(Front::Gallery),
                ToggleImmersive,
            ),
            (
                "Shift+T",
                Key::T,
                SHIFT,
                on(Front::Lightbox),
                TogglePhotostrip,
            ),
            (
                "plain t is a search",
                Key::t,
                NONE,
                on(Front::Lightbox),
                Pass,
            ),
            (
                "Shift+T in Compare",
                Key::T,
                SHIFT,
                on(Front::Compare),
                TogglePhotostrip,
            ),
            (
                "Shift+T in the editor",
                Key::T,
                SHIFT,
                on(Front::Editor),
                TogglePhotostrip,
            ),
            ("no strip here", Key::T, SHIFT, on(Front::Gallery), Pass),
            ("Ctrl+I", Key::i, CTRL, on(Front::Gallery), Pass),
            ("F11", Key::F11, NONE, on(Front::Editor), ToggleFullscreen),
        ]);
    }

    /// Issue #316: Edit, Export, Print, Favourite and Settings are Shift with
    /// one letter, never while typing or under a dialog or menu.
    #[test]
    fn photo_action_keys() {
        let editor = KeyContext {
            editor_open: true,
            ..on(Front::Editor)
        };
        for front in [Front::Gallery, Front::Lightbox, Front::Compare] {
            let typing = KeyContext {
                typing: Typing::Text,
                ..on(front)
            };
            let dialog = KeyContext {
                overlay_open: true,
                ..on(front)
            };
            for (key, plain, command) in [
                (Key::E, Key::e, EditPhoto),
                (Key::X, Key::x, ExportPhotos),
                (Key::P, Key::p, PrintPhotos),
                (Key::F, Key::f, ToggleFavorite),
                (Key::S, Key::s, OpenSettings),
            ] {
                assert_eq!(key_command(key, SHIFT, &on(front)), command);
                assert_eq!(key_command(plain, NONE, &on(front)), Pass);
                assert_eq!(key_command(key, SHIFT, &typing), Pass);
                assert_eq!(key_command(key, SHIFT, &dialog), Pass);
            }
        }
        check(&[
            (
                "Shift+E saves and closes the editor",
                Key::E,
                SHIFT,
                editor,
                EditorDone,
            ),
            ("Shift+X in it", Key::X, SHIFT, editor, EditorExport),
            ("no print in it", Key::P, SHIFT, editor, Pass),
            ("digits rate in it", Key::_4, NONE, editor, SetRating(4)),
            ("0 clears in it", Key::_0, NONE, editor, SetRating(0)),
            ("Ctrl+C stays the layers' copy", Key::c, CTRL, editor, Pass),
            ("Ctrl+V too", Key::v, CTRL, editor, Pass),
            (
                "Ctrl+V pastes edits",
                Key::v,
                CTRL,
                on(Front::Lightbox),
                PasteEdits,
            ),
            (
                "Ctrl+C on selected text copies the text",
                Key::c,
                CTRL,
                KeyContext {
                    text_selected: true,
                    ..on(Front::Gallery)
                },
                Pass,
            ),
            ("Undo", Key::z, CTRL, editor, EditorUndo),
            ("Redo", Key::y, CTRL, editor, EditorRedo),
            ("one modifier only", Key::Z, CTRL | SHIFT, editor, Pass),
            (
                "a caption keeps its own undo",
                Key::z,
                CTRL,
                KeyContext {
                    typing: Typing::Text,
                    ..editor
                },
                Pass,
            ),
            (
                "Settings from Albums",
                Key::S,
                SHIFT,
                on(Front::Albums),
                OpenSettings,
            ),
        ]);
    }

    /// The Settings page lists exactly the Shift letters the window answers.
    #[test]
    fn settings_lists_every_shift_letter() {
        let editor = KeyContext {
            editor_open: true,
            ..on(Front::Editor)
        };
        let fronts = [
            ("Photos", on(Front::Gallery)),
            ("Photo viewer", on(Front::Lightbox)),
            ("Compare", on(Front::Compare)),
            ("Photo editor", editor),
        ];
        for (group, context) in fronts {
            let listed = |letter: char| {
                crate::settings::SHORTCUTS
                    .iter()
                    .filter(|(title, _)| *title == group || *title == "Everywhere")
                    .flat_map(|(_, rows)| rows.iter())
                    .any(|(_, keys)| *keys == format!("<Shift>{letter}"))
            };
            for letter in 'a'..='z' {
                let key = Key::from_name(letter.to_uppercase().to_string()).unwrap();
                assert_eq!(
                    key_command(key, SHIFT, &context) != Pass,
                    listed(letter),
                    "Shift+{letter} in {group}"
                );
            }
        }
    }

    #[test]
    fn gallery_keys() {
        let gallery = on(Front::Gallery);
        let in_grid = KeyContext {
            focus_in_gallery: true,
            ..gallery
        };
        let in_sidebar = KeyContext {
            focus_in_sidebar: true,
            ..gallery
        };
        check(&[
            ("Up inside the sidebar", Key::Up, NONE, in_sidebar, Pass),
            ("Down inside the sidebar", Key::Down, NONE, in_sidebar, Pass),
            ("Menu inside the sidebar", Key::Menu, NONE, in_sidebar, Pass),
            (
                "Shift+F10 inside the sidebar",
                Key::F10,
                ModifierType::SHIFT_MASK,
                in_sidebar,
                Pass,
            ),
            ("F2 inside the sidebar", Key::F2, NONE, in_sidebar, Pass),
            (
                "Right inside the sidebar",
                Key::Right,
                NONE,
                in_sidebar,
                Pass,
            ),
            (
                "Page Down inside the sidebar still browses",
                Key::Page_Down,
                NONE,
                in_sidebar,
                GalleryBrowse { control: false },
            ),
            (
                "Ctrl+Down inside the sidebar still browses",
                Key::Down,
                CTRL,
                in_sidebar,
                GalleryBrowse { control: true },
            ),
            (
                "arrow outside the grid",
                Key::Left,
                NONE,
                gallery,
                GalleryBrowse { control: false },
            ),
            ("arrow inside the grid", Key::Left, NONE, in_grid, Pass),
            (
                "Page Down inside the grid",
                Key::Page_Down,
                NONE,
                in_grid,
                GalleryBrowse { control: false },
            ),
            (
                "Ctrl+Down inside the grid",
                Key::Down,
                CTRL,
                in_grid,
                GalleryBrowse { control: true },
            ),
            (
                "Ctrl+Home",
                Key::Home,
                CTRL,
                gallery,
                GalleryBrowse { control: true },
            ),
            ("Ctrl+Left", Key::Left, CTRL, gallery, Pass),
            ("Shift+Down", Key::Down, SHIFT, gallery, Pass),
            ("Alt+Home", Key::Home, ALT, gallery, Pass),
            (
                "date overview browses",
                Key::End,
                NONE,
                on(Front::DateOverview),
                GalleryBrowse { control: false },
            ),
            ("not on Albums", Key::End, NONE, on(Front::Albums), Pass),
            ("Ctrl+A", Key::a, CTRL, gallery, SelectAll),
            ("Ctrl+Shift+A", Key::A, CTRL | SHIFT, gallery, SelectAll),
            (
                "Ctrl+A off the gallery",
                Key::a,
                CTRL,
                on(Front::Lightbox),
                Pass,
            ),
            ("Ctrl+D", Key::d, CTRL, gallery, ClearSelection),
            ("Ctrl+Alt+D", Key::d, CTRL | ALT, gallery, Pass),
            ("0 clears", Key::_0, NONE, gallery, SetRating(0)),
            ("5", Key::_5, NONE, gallery, SetRating(5)),
            ("keypad 3", Key::KP_3, NONE, gallery, SetRating(3)),
            ("6 is reserved", Key::_6, NONE, gallery, Consume),
            (
                "digits on Albums are reserved",
                Key::_3,
                NONE,
                on(Front::Albums),
                Consume,
            ),
            ("Ctrl+1", Key::_1, CTRL, gallery, Pass),
        ]);
    }
}
