/// Photos dragged out of the gallery, by id, in gallery order. Only PIC's own
/// drop targets (the sidebar's albums) take it; no file leaves the library.
#[derive(Clone, Debug, PartialEq, Eq, glib::Boxed)]
#[boxed_type(name = "PicPhotoDrag")]
pub struct PhotoDrag(pub Vec<i64>);

/// What a gallery surface does with a photo at a selection position.
type PhotoPress = Rc<dyn Fn(u32, &SquareTile)>;

/// Let the selected photos be dragged out of a gallery surface.
///
/// Photos fill the gallery, so a drag from an unselected one stays the
/// selection box. Only a plain press on an already selected photo belongs to
/// this gesture: it is held until the pointer moves (the selection is
/// dragged) or is released (`click`: an ordinary click, which then selects
/// that photo alone). A second press within the double-click time is `open`.
/// Every other press goes on to the surface's own gestures untouched.
fn install_photo_drag(
    surface: &gtk::Widget,
    selection: &gtk::MultiSelection,
    collage_mode: &Rc<Cell<bool>>,
    click: PhotoPress,
    open: PhotoPress,
) {
    let held: Rc<RefCell<Option<(u32, SquareTile)>>> = Rc::new(RefCell::new(None));

    let press = gtk::GestureClick::new();
    press.set_button(1);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_pressed({
        let held = held.clone();
        let surface = surface.downgrade();
        let selection = selection.clone();
        let collage_mode = collage_mode.clone();
        move |gesture, presses, x, y| {
            let previous = held.take();
            if presses > 1 {
                // The surface never saw a held first press, so it would not
                // count this one as a double click.
                if let Some((position, tile)) = previous {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if presses == 2 {
                        open(position, &tile);
                    }
                }
                return;
            }
            let modified = gesture.current_event_state().intersects(
                gtk::gdk::ModifierType::CONTROL_MASK
                    | gtk::gdk::ModifierType::SHIFT_MASK
                    | gtk::gdk::ModifierType::ALT_MASK,
            );
            // A finger on a photo scrolls.
            let touch = gesture
                .current_event_device()
                .is_some_and(|device| device.source() == gtk::gdk::InputSource::Touchscreen);
            if modified || touch || collage_mode.get() {
                return;
            }
            let Some(photo) = surface
                .upgrade()
                .and_then(|surface| selected_photo_at(&surface, &selection, x, y))
            else {
                return;
            };
            held.replace(Some(photo));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    press.connect_released({
        let held = held.clone();
        move |_, _, _, _| {
            // Kept for the second press of a double click.
            let photo = held.borrow().clone();
            if let Some((position, tile)) = photo {
                click(position, &tile);
            }
        }
    });

    let source = gtk::DragSource::new();
    source.set_button(1);
    source.set_actions(gtk::gdk::DragAction::COPY);
    source.set_propagation_phase(gtk::PropagationPhase::Capture);
    source.connect_prepare({
        let held = held.clone();
        let selection = selection.clone();
        move |_, _, _| {
            held.borrow().as_ref()?;
            let ids = selected_positions(&selection)
                .into_iter()
                .filter_map(|position| selection.item(position).and_downcast::<PhotoObject>())
                .filter(|photo| photo.collage_draft().is_none())
                .map(|photo| photo.id_direct())
                .collect::<Vec<_>>();
            (!ids.is_empty())
                .then(|| gtk::gdk::ContentProvider::for_value(&PhotoDrag(ids).to_value()))
        }
    });
    source.connect_drag_begin({
        let selection = selection.clone();
        move |_, drag| {
            // Dragged, so not a click when the button comes up.
            if let Some((_, tile)) = held.take() {
                let count = selection.selection().size();
                gtk::DragIcon::for_drag(drag)
                    .downcast::<gtk::DragIcon>()
                    .expect("a drag's icon is a GtkDragIcon")
                    .set_child(Some(&photo_drag_icon(&tile, count)));
            }
        }
    });
    // On Wayland the desktop keeps the button's release during a drag. Seeing
    // it here means the button came up before the drag began, which GTK is not
    // told (GTK issue #8143): end it, or later drops would be taken for it.
    press.connect_unpaired_release({
        let source = source.downgrade();
        move |_, _, _, button, _| {
            if let Some(source) = source.upgrade().filter(|_| button == 1) {
                source.drag_cancel();
            }
        }
    });
    surface.add_controller(press.clone());
    surface.add_controller(source.clone());
    // Claiming the press must not take the sequence from the drag.
    press.group_with(&source);
}

/// The selected photo under a point of `surface`; none on an unselected
/// photo, a tile's button or outside a hexagon.
fn selected_photo_at(
    surface: &gtk::Widget,
    selection: &gtk::MultiSelection,
    x: f64,
    y: f64,
) -> Option<(u32, SquareTile)> {
    let picked = surface.pick(x, y, gtk::PickFlags::DEFAULT)?;
    let tile = picked
        .ancestor(SquareTile::static_type())
        .and_downcast::<SquareTile>()?;
    if picked
        .ancestor(gtk::Button::static_type())
        .is_some_and(|button| button.is_ancestor(&tile))
    {
        return None;
    }
    let id = tile.photo()?.id();
    let at = |position: u32| {
        selection
            .item(position)
            .and_downcast::<PhotoObject>()
            .is_some_and(|photo| photo.id_direct() == id)
    };
    // The tile's own index can be stale after photos were inserted.
    let position = tile
        .imp()
        .photo_index
        .get()
        .map(|index| index as u32)
        .filter(|position| at(*position))
        .or_else(|| (0..selection.n_items()).find(|position| at(*position)))?;
    selection.is_selected(position).then_some((position, tile))
}

/// The pressed photo's thumbnail, with the number of photos when it is not
/// the only one.
fn photo_drag_icon(tile: &SquareTile, count: u64) -> gtk::Widget {
    const SIZE: i32 = 96;
    let picture = gtk::Picture::new();
    picture.set_paintable(tile.transition_paintable().as_ref());
    picture.set_content_fit(gtk::ContentFit::Cover);
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("photo-drag-icon");
    frame.set_overflow(gtk::Overflow::Hidden);
    frame.set_size_request(SIZE, SIZE);
    picture.set_vexpand(true);
    // The thumbnail's own size must not set the icon's.
    let clamp = gtk::ScrolledWindow::new();
    clamp.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    clamp.set_vexpand(true);
    clamp.set_child(Some(&picture));
    frame.append(&clamp);
    let icon = gtk::Overlay::new();
    icon.set_child(Some(&frame));
    if count > 1 {
        let label = gtk::Label::new(Some(&count.to_string()));
        label.add_css_class("photo-drag-count");
        label.set_halign(gtk::Align::End);
        label.set_valign(gtk::Align::End);
        icon.add_overlay(&label);
    }
    icon.upcast()
}
