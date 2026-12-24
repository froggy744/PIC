fn schedule_scroll_restore(
    adjustment: Option<gtk::Adjustment>,
    scroll_y: f64,
    replace_generation: Rc<Cell<u64>>,
    generation: u64,
) {
    glib::idle_add_local_once(move || {
        if replace_generation.get() != generation {
            return;
        }
        if let Some(adjustment) = adjustment {
            let upper = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
            adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
        }
    });
}

/// One Folder photo line: the tile block (square thumbnail plus its optional
/// filename row) plus the 6 px top/bottom spacing every tile line carries.
fn folder_line_height(tile_height: i32, filename_visible: bool) -> i32 {
    tile_block_height(tile_height, filename_visible) + TILE_ROW_SPACING
}

impl Gallery {
    /// The tiles GTK holds for both surfaces, shown or recycled.
    fn realized_tiles(&self) -> Vec<SquareTile> {
        let mut tiles = Vec::new();
        collect_tiles(self.root.upcast_ref(), &mut tiles);
        collect_tiles(self.folder_sectioned_root.upcast_ref(), &mut tiles);
        tiles
    }
}

fn collect_tiles(widget: &gtk::Widget, tiles: &mut Vec<SquareTile>) {
    if let Some(tile) = widget.downcast_ref::<SquareTile>() {
        tiles.push(tile.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        collect_tiles(&current, tiles);
        child = current.next_sibling();
    }
}
