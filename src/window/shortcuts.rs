{
    // The window's one keyboard shortcut controller (candidate 23). It runs
    // in the capture phase, before the focused widget, so shortcuts work
    // whether the grid, a sidebar row or the viewer has focus, and so
    // GtkGridView does not take Space as a selection toggle. Which command a
    // key means is decided by `key_dispatch::key_command`; this adapter
    // gathers the context and carries the command out. The gallery's keys
    // arrive through `gallery_keys_slot`, filled once the gallery exists.
    let window_keys = gtk::EventControllerKey::new();
    window_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let lightbox_for_keys = lightbox.clone();
    let front_for_keys = front.clone();
    let space_open_slot_for_keys = space_open_slot.clone();
    let edit_space_slot_for_keys = edit_space_slot.clone();
    let edit_escape_slot_for_keys = edit_escape_slot.clone();
    let date_browser_back_for_keys = date_browser_back_slot.clone();
    let date_browser_forward_for_keys = date_browser_forward_slot.clone();
    let one_to_one_for_keys = info.one_to_one.clone();
    let space_toggle_in_progress_for_keys = space_toggle_in_progress.clone();
    let search_popup_for_keys = search_popup_slot.clone();
    let search_entry_for_keys = search_entry_slot.clone();
    let window_for_keys = window.clone();
    let immersive_active_for_keys = immersive_active.clone();
    let immersive_toggle_for_keys = immersive_toggle_slot.clone();
    let gallery_keys_for_keys = gallery_keys_slot.clone();
    let compare_keys_for_keys = compare_keys_slot.clone();
    let collage_keys_for_keys = collage_keys_slot.clone();
    let editor_keys_for_keys = editor_keys_slot.clone();
    let settings_for_keys = settings_slot.clone();
    let edit_for_keys = info.edit.clone();
    let export_for_keys = info.export.clone();
    let print_for_keys = info.print.clone();
    let favorite_for_keys = info.favorite.clone();
    let help_keys_for_keys = help_keys_slot.clone();
    let filter_for_keys = filter.clone();
    let connection_for_keys = connection.clone();
    let navigate_for_keys = library_navigation_slot.clone();
    // Keys and the mouse's Back/Forward buttons (issue #275) share this one
    // dispatcher, so mouse Back closes exactly what Escape closes. `button`
    // is 0 for a key press.
    let dispatch = Rc::new(move |key: gtk::gdk::Key,
                                 modifiers: gtk::gdk::ModifierType,
                                 button: u32|
          -> glib::Propagation {
        // Walk the focus chain so both entries (Editable) and the editor's
        // TextView (not Editable) count as typing. An empty search field
        // can keep focus after gallery navigation; Space still opens there.
        let focused = gtk::prelude::RootExt::focus(&window_for_keys);
        // An open sidebar row menu keeps its own keys (arrows, Space,
        // Escape), and a digit there must not rate photos.
        if button == 0 && sidebar::focus_in_row_menu(focused.clone()) {
            return glib::Propagation::Proceed;
        }
        let chain = || std::iter::successors(focused.clone(), |widget| widget.parent());
        let typing = if !chain().any(|widget| widget.is::<gtk::Editable>() || widget.is::<gtk::TextView>()) {
            key_dispatch::Typing::No
        } else if chain().any(|widget| {
            widget
                .downcast::<gtk::SearchEntry>()
                .ok()
                .is_some_and(|entry| entry.text().is_empty())
        }) {
            key_dispatch::Typing::EmptySearch
        } else {
            key_dispatch::Typing::Text
        };
        let gallery_keys = gallery_keys_for_keys.borrow().clone();
        let context = key_dispatch::KeyContext {
            front: front_for_keys.current(),
            typing,
            editor_open: edit_escape_slot_for_keys.borrow().is_some(),
            video: lightbox_for_keys
                .current_photo()
                .is_some_and(|photo| photo.is_clip()),
            context_menu_open: photo_context_menu_is_open(),
            immersive: immersive_active_for_keys.get(),
            search_suggestions_shown: search_popup_for_keys
                .borrow()
                .as_ref()
                .is_some_and(|popup| popup.is_visible()),
            search_active: search_entry_for_keys
                .borrow()
                .as_ref()
                .is_some_and(|entry| !entry.text().is_empty()),
            several_selected: gallery_keys
                .as_ref()
                .is_some_and(|keys| (keys.several_selected)()),
            focus_in_gallery: gallery_keys
                .as_ref()
                .is_some_and(|keys| (keys.focus_in_gallery)()),
            focus_in_sidebar: chain().any(|widget| sidebar::is_sidebar(&widget)),
            help_open: help_keys_for_keys
                .borrow()
                .as_ref()
                .is_some_and(|(open, _)| open()),
            album_open: matches!(filter_for_keys.get(), sidebar::SidebarFilter::Album(_))
                && window_for_keys.visible_dialog().is_none(),
            overlay_open: photo_context_menu_is_open()
                || window_for_keys.visible_dialog().is_some()
                || chain().any(|widget| widget.is::<gtk::Popover>()),
            text_selected: chain().any(|widget| {
                widget
                    .downcast_ref::<gtk::Label>()
                    .is_some_and(|label| label.selection_bounds().is_some())
            }),
        };
        // A photo action is its bottom bar button, wherever the toolbar has
        // it: the same photos, and nothing while the button is disabled.
        let press = |button: &gtk::Button| {
            if !button.is_sensitive() {
                return glib::Propagation::Proceed;
            }
            button.emit_clicked();
            glib::Propagation::Stop
        };
        let handled = |done: bool| {
            if done {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        };
        use key_dispatch::KeyCommand as Command;
        let command = if button == 0 {
            key_dispatch::key_command(key, modifiers, &context)
        } else {
            key_dispatch::mouse_command(button, &context)
        };
        match command {
            Command::Pass => glib::Propagation::Proceed,
            Command::Consume => glib::Propagation::Stop,
            Command::EditorEscape => {
                // Clone before invoking: closing clears this slot.
                let escape = edit_escape_slot_for_keys.borrow().clone();
                handled(escape.map(|escape| escape()).is_some())
            }
            Command::ContextMenu(key) => handled(photo_context_menu_key(key)),
            Command::DismissContextMenu => {
                dismiss_active_photo_context_menu();
                let root = lightbox_for_keys.root.clone();
                glib::idle_add_local_once(move || {
                    if root.is_visible() {
                        root.grab_focus();
                    }
                });
                glib::Propagation::Stop
            }
            Command::CloseViewer => {
                lightbox_for_keys.request_close();
                glib::Propagation::Stop
            }
            Command::OpenCompare
            | Command::CloseCompare
            | Command::CompareBack
            | Command::CompareCandidate(_)
            | Command::ComparePromote
            | Command::CompareToggleSync
            | Command::CompareSwitchPane => {
                // Compare's adapter carries these out; it fills the slot.
                let run = compare_keys_for_keys.borrow().clone();
                handled(run.is_some_and(|run| run(command)))
            }
            Command::ClearSearch => {
                // The entry's own stop-search: closes the suggestions and
                // clears the text, which rebuilds the destination's view.
                if let Some(entry) = search_entry_for_keys.borrow().as_ref() {
                    entry.emit_stop_search();
                }
                glib::Propagation::Stop
            }
            Command::LeaveImmersive | Command::ToggleImmersive => {
                let toggle = immersive_toggle_for_keys.borrow().as_ref().cloned();
                // Switch widget parenting after key dispatch; GTK may still
                // be snapshotting the gallery during a capture-phase handler.
                handled(toggle.map(|toggle| glib::idle_add_local_once(move || toggle())).is_some())
            }
            Command::TogglePhotostrip => {
                crate::photostrip::toggle(&connection_for_keys.borrow());
                glib::Propagation::Stop
            }
            Command::CollageUndo | Command::CollageRedo => {
                // The collage editor carries these out; it fills the slot.
                let run = collage_keys_for_keys.borrow().clone();
                handled(run.is_some_and(|run| run(command)))
            }
            Command::EditorUndo
            | Command::EditorRedo
            | Command::EditorExport
            | Command::EditorDone => {
                // The photo editor carries these out; it fills the slot.
                let run = editor_keys_for_keys.borrow().clone();
                handled(run.is_some_and(|run| run(command)))
            }
            Command::EditPhoto => press(&edit_for_keys),
            Command::ExportPhotos => press(&export_for_keys),
            Command::PrintPhotos => press(&print_for_keys),
            Command::ToggleFavorite => press(&favorite_for_keys),
            Command::OpenSettings => {
                let open = settings_for_keys.borrow().clone();
                handled(open.map(|open| open(None)).is_some())
            }
            Command::CloseHelp => {
                let close = help_keys_for_keys.borrow().as_ref().map(|(_, close)| close.clone());
                handled(close.map(|close| close()).is_some())
            }
            Command::AlbumsHome => {
                let navigate = navigate_for_keys.borrow().clone();
                // After the press, like leaving Immersive Mode above.
                handled(
                    navigate
                        .map(|navigate| {
                            glib::idle_add_local_once(move || {
                                navigate(sidebar::SidebarFilter::Albums)
                            })
                        })
                        .is_some(),
                )
            }
            Command::DateBrowserBack => handled(
                date_browser_back_for_keys
                    .borrow()
                    .as_ref()
                    .is_some_and(|back| back()),
            ),
            Command::DateBrowserForward => handled(
                date_browser_forward_for_keys
                    .borrow()
                    .as_ref()
                    .is_some_and(|forward| forward()),
            ),
            Command::ToggleFullscreen => {
                if window_for_keys.is_fullscreen() {
                    window_for_keys.unfullscreen();
                } else {
                    window_for_keys.fullscreen();
                }
                glib::Propagation::Stop
            }
            Command::ViewerPhoto(direction) => {
                lightbox_for_keys.navigate_photo(direction);
                glib::Propagation::Stop
            }
            Command::ViewerCollection(direction) => {
                lightbox_for_keys.navigate_collection(direction);
                glib::Propagation::Stop
            }
            Command::EditorSpace => {
                // The editor's own Space: Fit / 1:1. Typing in its text box
                // never gets here. Space must not open the viewer.
                let space = edit_space_slot_for_keys.borrow().clone();
                if let Some(space) = space {
                    space();
                }
                glib::Propagation::Stop
            }
            Command::ViewerToggleOneToOne => {
                space_toggle_in_progress_for_keys.set(true);
                one_to_one_for_keys.set_active(!one_to_one_for_keys.is_active());
                glib::Propagation::Stop
            }
            Command::ViewerPlayPause => {
                lightbox_for_keys.toggle_playback();
                glib::Propagation::Stop
            }
            Command::OpenSelected => {
                if let Some(open_selected) = space_open_slot_for_keys.borrow().as_ref() {
                    open_selected();
                }
                glib::Propagation::Stop
            }
            Command::GalleryBrowse { .. }
            | Command::SelectAll
            | Command::ClearSelection
            | Command::CopyEdits
            | Command::PasteEdits
            | Command::SetRating(_) => {
                handled(gallery_keys.is_some_and(|keys| (keys.run)(command, key)))
            }
        }
    });
    window_keys.connect_key_pressed({
        let dispatch = dispatch.clone();
        move |_, key, _, modifiers| dispatch(key, modifiers, 0)
    });
    let gallery_keys_for_release = gallery_keys_slot.clone();
    window_keys.connect_key_released(move |_, key, _, _| {
        if matches!(key, gtk::gdk::Key::Page_Up | gtk::gdk::Key::Page_Down) {
            let page_released = gallery_keys_for_release
                .borrow()
                .as_ref()
                .map(|keys| keys.page_released.clone());
            if let Some(page_released) = page_released {
                page_released();
            }
        }
    });
    window.add_controller(window_keys);

    // Capture phase, like the keys: the gallery, viewer or editor under the
    // pointer never sees a Back/Forward press the window acts on.
    let mouse_history = gtk::GestureClick::new();
    mouse_history.set_button(0);
    mouse_history.set_propagation_phase(gtk::PropagationPhase::Capture);
    mouse_history.connect_pressed(move |gesture, _, _, _| {
        let button = gesture.current_button();
        if !matches!(button, key_dispatch::MOUSE_BACK | key_dispatch::MOUSE_FORWARD) {
            return;
        }
        // Back is Escape (`mouse_command`); the key is what its runners see.
        let modifiers = gesture.current_event_state();
        if dispatch(gtk::gdk::Key::Escape, modifiers, button) == glib::Propagation::Stop {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    window.add_controller(mouse_history);
}
