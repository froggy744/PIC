fn history_button_updater(
    session: Rc<RefCell<EditSession>>,
    undo: gtk::Button,
    redo: gtk::Button,
) -> Rc<dyn Fn()> {
    Rc::new(move || {
        undo.set_sensitive(session.borrow().can_undo());
        redo.set_sensitive(session.borrow().can_redo());
    })
}

fn connect_history_actions(undo: &gtk::Button, redo: &gtk::Button, changes: &EditChanges) {
    let undoes = changes.clone();
    undo.connect_clicked(move |_| undoes.undo());
    let redoes = changes.clone();
    redo.connect_clicked(move |_| redoes.redo());
}
