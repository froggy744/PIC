use std::cell::RefCell;
use std::collections::VecDeque;

use gtk::prelude::*;
use gtk4 as gtk;

/// The thumbnail file, its rotation and edit, and the photo's long edge.
type ThumbnailKey = (String, i32, String, u32);

thread_local! {
    static EDITED_THUMBNAIL_CACHE: RefCell<VecDeque<(ThumbnailKey, gtk::gdk::Paintable)>> =
        RefCell::new(VecDeque::new());
}
const EDITED_THUMBNAIL_CACHE_CAPACITY: usize = 96;

/// Load a cached thumbnail and apply PIC's non-destructive presentation edits.
/// EXIF orientation is already baked into the thumbnail cache. The database
/// rotation and edit recipe are presentation metadata applied here without
/// touching the original file. `source_long_edge` is the photo's own size, for
/// the strength of Sharpen, Noise and Grain (`render_thumbnail`).
pub fn edited_thumbnail(
    path: &str,
    rotation: i32,
    edit_recipe: &str,
    source_long_edge: u32,
) -> Option<gtk::gdk::Paintable> {
    let rotation = rotation.rem_euclid(360);
    let recipe = crate::edit::EditRecipe::decode(edit_recipe);
    if rotation == 0 && recipe.is_default() {
        return None;
    }
    let key = (
        path.to_string(),
        rotation,
        edit_recipe.to_string(),
        source_long_edge,
    );
    if let Some(cached) = cache_get(&key) {
        return Some(cached);
    }
    let image =
        crate::edit::render::render_thumbnail(path, rotation, &recipe, source_long_edge).ok()?;
    let width = image.width() as i32;
    let height = image.height() as i32;
    let bytes = glib::Bytes::from_owned(image.into_raw());
    let texture = gtk::gdk::MemoryTexture::new(
        width,
        height,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        width as usize * 4,
    );
    let paintable: gtk::gdk::Paintable = texture.upcast();
    cache_insert(key, paintable.clone());
    Some(paintable)
}

fn cache_get(key: &ThumbnailKey) -> Option<gtk::gdk::Paintable> {
    EDITED_THUMBNAIL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let position = cache.iter().position(|(cached, _)| cached == key)?;
        let entry = cache.remove(position)?;
        let paintable = entry.1.clone();
        cache.push_back(entry);
        Some(paintable)
    })
}

fn cache_insert(key: ThumbnailKey, paintable: gtk::gdk::Paintable) {
    EDITED_THUMBNAIL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|(cached, _)| *cached != key);
        cache.push_back((key, paintable));
        while cache.len() > EDITED_THUMBNAIL_CACHE_CAPACITY {
            cache.pop_front();
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn quarter_turn_swaps_thumbnail_axes() {
        let image = image::RgbaImage::new(3, 2);
        assert_eq!(
            crate::edit::render::apply_library_rotation(image.clone(), 90).dimensions(),
            (2, 3)
        );
        assert_eq!(
            crate::edit::render::apply_library_rotation(image, 270).dimensions(),
            (2, 3)
        );
    }

    #[test]
    fn half_turn_keeps_thumbnail_axes() {
        let image = image::RgbaImage::new(3, 2);
        assert_eq!(
            crate::edit::render::apply_library_rotation(image, 180).dimensions(),
            (3, 2)
        );
    }
}
