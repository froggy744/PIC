// My Presets (Edit > Filters): saved styles as tiles that show the open photo.
// What a style is and how it is applied: `super::presets`. Those that came from
// Lightroom have a section of their own, Imported, and are otherwise the same.

/// Tiles drawn at a time, so the first of many do not wait for the last.
const PRESET_TILES_AT_ONCE: usize = 12;

struct PresetSection {
    connection: Rc<RefCell<Connection>>,
    session: Rc<RefCell<EditSession>>,
    proxy: ProxyFeed,
    is_raw: bool,
    grid: gtk::FlowBox,
    hint: gtk::Label,
    save: gtk::Button,
    imported_grid: gtk::FlowBox,
    imported_hint: gtk::Label,
    import: gtk::Button,
    tiles: RefCell<Vec<PresetTile>>,
    /// The edit the tiles were last drawn for.
    drawn: RefCell<Option<EditRecipe>>,
    /// Changes with every drawing, so a late one is dropped.
    drawing: Cell<u32>,
    /// What the editor does after an edit; emptied when it closes.
    edited: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
}

struct PresetTile {
    preset: crate::db::EditPreset,
    button: gtk::ToggleButton,
    picture: gtk::Picture,
}

impl PresetSection {
    fn new(
        parent: &gtk::Box,
        connection: Rc<RefCell<Connection>>,
        session: Rc<RefCell<EditSession>>,
        proxy: ProxyFeed,
        is_raw: bool,
    ) -> Rc<Self> {
        editor_section_divider(parent);
        let save = gtk::Button::with_label("Save as preset…");
        save.set_tooltip_text(Some("Save this photo's style to use on other photos"));
        editor_heading_with_actions(parent, "MY PRESETS", &[save.upcast_ref()]);
        let hinted_grid = |text| {
            let hint = gtk::Label::new(Some(text));
            hint.set_xalign(0.0);
            hint.set_wrap(true);
            hint.add_css_class("dim-label");
            parent.append(&hint);
            let grid = filter_grid();
            parent.append(&grid);
            (hint, grid)
        };
        let (hint, grid) =
            hinted_grid("Save the style of this photo and use it on others with one click.");
        editor_section_divider(parent);
        let import = gtk::Button::with_label("Import…");
        import.set_tooltip_text(Some("Import Lightroom presets (.xmp, .lrtemplate)"));
        editor_heading_with_actions(parent, "IMPORTED", &[import.upcast_ref()]);
        let (imported_hint, imported_grid) = hinted_grid(
            "Use your Lightroom presets here: choose one or more .xmp or .lrtemplate files.",
        );

        let section = Rc::new(Self {
            connection,
            session,
            proxy,
            is_raw,
            grid,
            hint,
            save,
            imported_grid,
            imported_hint,
            import,
            tiles: RefCell::new(Vec::new()),
            drawn: RefCell::new(None),
            drawing: Cell::new(0),
            edited: Rc::new(RefCell::new(None)),
        });
        let weak = Rc::downgrade(&section);
        section.save.connect_clicked(move |_| {
            if let Some(section) = weak.upgrade() {
                section.ask_to_save();
            }
        });
        let weak = Rc::downgrade(&section);
        section.import.connect_clicked(move |_| {
            if let Some(section) = weak.upgrade() {
                section.choose_imports();
            }
        });
        let weak = Rc::downgrade(&section);
        section.save.connect_map(move |_| {
            if let Some(section) = weak.upgrade() {
                section.draw();
            }
        });
        section.reload();
        section
    }

    /// Read the presets again and build their tiles.
    fn reload(self: &Rc<Self>) {
        let presets = crate::db::edit_presets(&self.connection.borrow()).unwrap_or_else(|error| {
            eprintln!("PIC_EDIT presets: {error}");
            Vec::new()
        });
        for (grid, hint, imported) in [
            (&self.grid, &self.hint, false),
            (&self.imported_grid, &self.imported_hint, true),
        ] {
            while let Some(child) = grid.first_child() {
                grid.remove(&child);
            }
            let any = presets.iter().any(|preset| preset.imported == imported);
            hint.set_visible(!any);
            grid.set_visible(any);
        }
        let tiles = presets
            .into_iter()
            .map(|preset| self.tile(preset))
            .collect();
        self.tiles.replace(tiles);
        self.drawn.take();
        self.follow();
        self.draw();
    }

    fn tile(self: &Rc<Self>, preset: crate::db::EditPreset) -> PresetTile {
        let (button, picture, _) = filter_tile(&preset.name, false);
        let grid = if preset.imported {
            &self.imported_grid
        } else {
            &self.grid
        };
        grid.insert(&button, -1);
        let (weak, id) = (Rc::downgrade(self), preset.id);
        // Only a click by the user: `follow` sets the tile itself.
        button.connect_clicked(move |_| {
            if let Some(section) = weak.upgrade() {
                section.apply(id);
            }
        });
        let menu = gtk::GestureClick::new();
        menu.set_button(3);
        let weak = Rc::downgrade(self);
        menu.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(section) = weak.upgrade() {
                section.show_menu(id);
            }
        });
        button.add_controller(menu);
        PresetTile {
            preset,
            button,
            picture,
        }
    }

    fn preset(&self, id: i64) -> Option<crate::db::EditPreset> {
        let tiles = self.tiles.borrow();
        let tile = tiles.iter().find(|tile| tile.preset.id == id)?;
        Some(tile.preset.clone())
    }

    /// Mark the preset the photo has now. Call after every edit.
    fn follow(&self) {
        let recipe = self.session.borrow().recipe.clone();
        self.save
            .set_sensitive(!super::presets::style_of(&recipe, true).is_empty());
        let now = recipe.encode();
        for tile in self.tiles.borrow().iter() {
            // As text: a saved style is rounded, a slider is not.
            let styled = super::presets::apply(&recipe, &tile.preset, self.is_raw).encode();
            tile.button.set_active(styled == now);
        }
    }

    fn apply(&self, id: i64) {
        let Some(preset) = self.preset(id) else {
            return;
        };
        let before = self.session.borrow().recipe.clone();
        let next = super::presets::apply(&before, &preset, self.is_raw);
        if next.encode() == before.encode() {
            self.follow();
            return;
        }
        self.session.borrow_mut().replace(next);
        let edited = self.edited.borrow().clone();
        if let Some(edited) = edited {
            edited();
        }
    }

    /// Draw the open photo in every style, while the tab is on screen.
    fn draw(self: &Rc<Self>) {
        if !self.save.is_mapped() || self.tiles.borrow().is_empty() {
            return;
        }
        let recipe = self.session.borrow().recipe.clone();
        if self.drawn.borrow().as_ref() == Some(&recipe) {
            return;
        }
        let drawing = self.drawing.get().wrapping_add(1);
        self.drawing.set(drawing);
        if self.draw_from(0, drawing, &recipe) {
            self.drawn.replace(Some(recipe));
        } else {
            // The photo is still opening.
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                if let Some(section) = weak.upgrade() {
                    if section.drawing.get() == drawing {
                        section.draw();
                    }
                }
            });
        }
    }

    /// Draw the tiles from `first` on, a few at a time. `false`: the photo is
    /// not open yet.
    fn draw_from(self: &Rc<Self>, first: usize, drawing: u32, recipe: &EditRecipe) -> bool {
        let styles: Vec<EditRecipe> = self
            .tiles
            .borrow()
            .iter()
            .skip(first)
            .take(PRESET_TILES_AT_ONCE)
            .map(|tile| super::presets::apply(recipe, &tile.preset, self.is_raw))
            .collect();
        if styles.is_empty() {
            return true;
        }
        let recipe = recipe.clone();
        let edge = FILTER_TILE_PREVIEW_WIDTH as u32 * FILTER_TILE_SUPERSAMPLE;
        let weak = Rc::downgrade(self);
        self.proxy.styles(styles, edge, move |images| {
            let Some(section) = weak.upgrade() else {
                return;
            };
            if section.drawing.get() != drawing {
                return;
            }
            for (tile, image) in section.tiles.borrow().iter().skip(first).zip(images) {
                let Some(image) = image else {
                    continue;
                };
                let (width, height) = image.dimensions();
                let side = width.min(height);
                let square = image::imageops::crop_imm(
                    &image,
                    (width - side) / 2,
                    (height - side) / 2,
                    side,
                    side,
                )
                .to_image();
                let texture = gtk::gdk::MemoryTexture::new(
                    side as i32,
                    side as i32,
                    gtk::gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(square.into_raw()),
                    side as usize * 4,
                );
                // At the tile's own size, or the sharper picture widens it.
                let edge = FILTER_TILE_PREVIEW_WIDTH as f32;
                let snapshot = gtk::Snapshot::new();
                snapshot.append_texture(&texture, &gtk::graphene::Rect::new(0.0, 0.0, edge, edge));
                let size = gtk::graphene::Size::new(edge, edge);
                tile.picture
                    .set_paintable(snapshot.to_paintable(Some(&size)).as_ref());
            }
            // The rest waits while the tab is away.
            if section.save.is_mapped() {
                section.draw_from(first + PRESET_TILES_AT_ONCE, drawing, &recipe);
            } else {
                section.drawn.take();
            }
        })
    }

    fn choose_imports(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Lightroom presets"));
        filter.add_suffix("xmp");
        filter.add_suffix("lrtemplate");
        let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Import Lightroom Presets")
            .accept_label("Import")
            .filters(&filters)
            .modal(true)
            .build();
        let window = self.import.root().and_downcast::<gtk::Window>();
        let weak = Rc::downgrade(self);
        dialog.open_multiple(
            window.as_ref(),
            None::<&gtk::gio::Cancellable>,
            move |chosen| {
                // An error: nothing was chosen.
                let (Some(section), Ok(chosen)) = (weak.upgrade(), chosen) else {
                    return;
                };
                let files = (0..chosen.n_items())
                    .filter_map(|index| chosen.item(index).and_downcast::<gtk::gio::File>())
                    .collect();
                section.import_files(files);
            },
        );
    }

    /// Read `files` off the main thread, as they may be on a share, and save
    /// them as imported presets.
    fn import_files(self: &Rc<Self>, files: Vec<gtk::gio::File>) {
        self.import.set_sensitive(false);
        let files: Vec<String> = files.iter().map(|file| file.uri().into()).collect();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let read = gtk::gio::spawn_blocking(move || {
                files
                    .iter()
                    .map(|uri| {
                        let file = gtk::gio::File::for_uri(uri);
                        let name = file.basename().unwrap_or_default();
                        let content = file.load_contents(None::<&gtk::gio::Cancellable>);
                        (
                            name.to_string_lossy().into_owned(),
                            content.ok().map(|(bytes, _)| bytes.to_vec()),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            let Some(section) = weak.upgrade() else {
                return;
            };
            section.import.set_sensitive(true);
            let report = super::presets::import_lightroom(&section.connection.borrow(), &read);
            let (heading, body) = match report {
                Ok(report) => {
                    section.reload();
                    report.message()
                }
                Err(error) => ("Could not import the presets".to_owned(), error.to_string()),
            };
            let dialog = adw::AlertDialog::builder()
                .heading(heading)
                .body(body)
                .close_response("close")
                .build();
            dialog.add_response("close", "Close");
            dialog.present(Some(&section.import));
        });
    }

    fn show_menu(self: &Rc<Self>, id: i64) {
        let Some(button) = self
            .tiles
            .borrow()
            .iter()
            .find(|tile| tile.preset.id == id)
            .map(|tile| tile.button.clone())
        else {
            return;
        };
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let popover = gtk::Popover::new();
        popover.set_child(Some(&list));
        popover.set_parent(&button);
        let actions: [(&str, fn(&Rc<Self>, i64)); 3] = [
            ("Rename…", Self::ask_to_rename),
            ("Update From This Photo", Self::update),
            ("Delete…", Self::ask_to_delete),
        ];
        for (label, action) in actions {
            let row = gtk::Button::with_label(label);
            row.add_css_class("flat");
            if let Some(label) = row.child().and_downcast::<gtk::Label>() {
                label.set_xalign(0.0);
            }
            if label.starts_with("Update") {
                row.set_sensitive(self.save.is_sensitive());
            }
            let (weak, popover) = (Rc::downgrade(self), popover.downgrade());
            row.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                // Once the menu has closed: the action may remove its tile.
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(section) = weak.upgrade() {
                        action(&section, id);
                    }
                });
            });
            list.append(&row);
        }
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || {
                if popover.parent().is_some() {
                    popover.unparent();
                }
            });
        });
        popover.popup();
    }

    fn ask_to_save(self: &Rc<Self>) {
        let light = gtk::CheckButton::with_label("Include exposure and white balance");
        light.set_tooltip_text(Some("Off: each photo keeps its own"));
        let (weak, include) = (Rc::downgrade(self), light.clone());
        self.ask_name("Save as Preset", "Save", None, Some(&light), move |name| {
            let Some(section) = weak.upgrade() else {
                return;
            };
            let with_light = include.is_active();
            let style = super::presets::style_of(&section.session.borrow().recipe, with_light);
            let saved =
                crate::db::add_edit_preset(&section.connection.borrow(), name, &style, with_light);
            section.stored(saved.map(|_| ()));
        });
    }

    fn ask_to_rename(self: &Rc<Self>, id: i64) {
        let Some(preset) = self.preset(id) else {
            return;
        };
        let weak = Rc::downgrade(self);
        let current = preset.clone();
        self.ask_name(
            "Rename Preset",
            "Rename",
            Some(&current),
            None,
            move |name| {
                if let Some(section) = weak.upgrade() {
                    section.store(&crate::db::EditPreset {
                        name: name.to_owned(),
                        ..preset.clone()
                    });
                }
            },
        );
    }

    fn update(self: &Rc<Self>, id: i64) {
        let Some(mut preset) = self.preset(id) else {
            return;
        };
        preset.recipe = super::presets::style_of(&self.session.borrow().recipe, preset.with_light);
        self.store(&preset);
    }

    fn ask_to_delete(self: &Rc<Self>, id: i64) {
        let Some(preset) = self.preset(id) else {
            return;
        };
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Delete “{}”?", preset.name))
            .body("Photos that use it keep their edits.")
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("delete", "Delete");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("delete"), move |_, _| {
            if let Some(section) = weak.upgrade() {
                let deleted = crate::db::delete_edit_preset(&section.connection.borrow(), id);
                section.stored(deleted);
            }
        });
        dialog.present(Some(&self.save));
    }

    fn store(self: &Rc<Self>, preset: &crate::db::EditPreset) {
        let stored = crate::db::update_edit_preset(&self.connection.borrow(), preset);
        self.stored(stored);
    }

    fn stored(self: &Rc<Self>, result: anyhow::Result<()>) {
        self.reload();
        if let Err(error) = result {
            let dialog = adw::AlertDialog::builder()
                .heading("Could not save the preset")
                .body(error.to_string())
                .close_response("close")
                .build();
            dialog.add_response("close", "Close");
            dialog.present(Some(&self.save));
        }
    }

    /// Ask for a free name; `current` is the preset being renamed. `light` is
    /// shown under the name and decides what there is to save.
    fn ask_name(
        self: &Rc<Self>,
        heading: &str,
        confirm: &str,
        current: Option<&crate::db::EditPreset>,
        light: Option<&gtk::CheckButton>,
        named: impl Fn(&str) + 'static,
    ) {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .close_response("cancel")
            .default_response("confirm")
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("confirm", confirm);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Preset name"));
        entry.set_activates_default(true);
        entry.set_max_length(60);
        content.append(&entry);
        let problem = gtk::Label::new(None);
        problem.set_xalign(0.0);
        problem.set_wrap(true);
        problem.add_css_class("dim-label");
        if let Some(light) = light {
            content.append(light);
        }
        content.append(&problem);
        dialog.set_extra_child(Some(&content));

        let taken: Vec<String> = self
            .tiles
            .borrow()
            .iter()
            .filter(|tile| current.is_none_or(|current| current.id != tile.preset.id))
            .map(|tile| tile.preset.name.to_lowercase())
            .collect();
        let check: Rc<dyn Fn()> = {
            let (dialog, entry, light) = (dialog.downgrade(), entry.downgrade(), light.cloned());
            let recipe = self.session.borrow().recipe.clone();
            Rc::new(move || {
                let (Some(dialog), Some(entry)) = (dialog.upgrade(), entry.upgrade()) else {
                    return;
                };
                let name = entry.text().trim().to_lowercase();
                let empty = light.as_ref().is_some_and(|light| {
                    super::presets::style_of(&recipe, light.is_active()).is_empty()
                });
                let text = if taken.contains(&name) {
                    "Another preset has this name."
                } else if empty {
                    "Only exposure or white balance is changed: include them to save."
                } else {
                    ""
                };
                problem.set_text(text);
                problem.set_visible(!text.is_empty());
                dialog.set_response_enabled("confirm", text.is_empty() && !name.is_empty());
            })
        };
        if let Some(current) = current {
            entry.set_text(&current.name);
        }
        check();
        let changed = check.clone();
        entry.connect_changed(move |_| changed());
        if let Some(light) = light {
            // Weak: `check` holds the box itself.
            let check = Rc::downgrade(&check);
            light.connect_toggled(move |_| {
                if let Some(check) = check.upgrade() {
                    check();
                }
            });
        }
        let name = entry.clone();
        dialog.connect_response(Some("confirm"), move |_, _| named(name.text().trim()));
        dialog.present(Some(&self.save));
        entry.grab_focus();
    }
}
