/// Which pixels a viewer texture holds: the photo's file as it was, turned
/// and edited as it was. Everything that changes the pixels at a given size
/// belongs here and nowhere else (candidate 138).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct PhotoPixels {
    path: String,
    mtime: i64,
    size_bytes: i64,
    rotation: i32,
    edit_recipe: String,
    /// The photo's long edge, so effects sized in source pixels look the
    /// same at the viewer's size as in a full-size export.
    source_long_edge: u32,
}

impl PhotoPixels {
    fn of(photo: &PhotoObject) -> Self {
        Self {
            path: photo.path(),
            mtime: photo.mtime(),
            size_bytes: photo.size_bytes(),
            rotation: photo.rotation(),
            edit_recipe: photo.edit_recipe(),
            source_long_edge: photo.width().max(photo.height()).max(0) as u32,
        }
    }

    /// The same file, unchanged, turned the same way; the edit may differ.
    fn same_but_for_the_edit(&self, other: &Self) -> bool {
        Self {
            edit_recipe: other.edit_recipe.clone(),
            ..self.clone()
        } == *other
    }
}

/// Pixels of a photo at one size: what is decoded, and what is kept.
/// `u32::MAX` on both axes asks for every pixel of the photo (1:1).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ViewerRequestKey {
    pixels: PhotoPixels,
    target_width: u32,
    target_height: u32,
}

impl ViewerRequestKey {
    fn new(photo: &PhotoObject, (target_width, target_height): (u32, u32)) -> Self {
        Self {
            pixels: PhotoPixels::of(photo),
            target_width,
            target_height,
        }
    }

    fn is_native(&self) -> bool {
        self.target_width == u32::MAX && self.target_height == u32::MAX
    }

    /// Whether these are pixels of `photo` as it is now, at whatever size.
    fn shows(&self, photo: &PhotoObject) -> bool {
        self.pixels == PhotoPixels::of(photo)
    }
}

// Full-size RAW/NEF viewer decodes can be expensive. Keep enough recently
// viewed display textures in RAM that stepping back through a burst is served
// from the cache instead of decoding again.
const DISPLAY_TEXTURE_CACHE_CAPACITY: usize = 32;
// Texture memory scales with the viewport, so a pure count is unsafe on large
// displays: a 4K viewer texture is ~33 MB. Cap total cached pixels as well and
// evict least-recently-used entries past either limit. At the default window
// size a texture is ~3.5 MB, so the count limit binds first and the budget only
// protects large/zoomed viewports.
const DISPLAY_TEXTURE_CACHE_BYTE_BUDGET: usize = 256 * 1024 * 1024;

/// **Viewer textures**: the pictures a pane keeps to show again at once. A
/// handle; clones share the store.
#[derive(Clone, Default)]
struct ViewerTextures(Rc<ViewerTexturesInner>);

#[derive(Default)]
struct ViewerTexturesInner {
    /// Fit and zoomed pictures, the last used first.
    recent: RefCell<VecDeque<(ViewerRequestKey, gtk::gdk::MemoryTexture)>>,
    /// Every pixel of the photo last shown at 1:1.
    native: RefCell<Option<(PhotoPixels, gtk::gdk::MemoryTexture)>>,
}

fn texture_bytes(texture: &gtk::gdk::MemoryTexture) -> usize {
    (texture.width().max(0) as usize)
        .saturating_mul(texture.height().max(0) as usize)
        .saturating_mul(4)
}

impl ViewerTextures {
    fn get(&self, key: &ViewerRequestKey) -> Option<gtk::gdk::MemoryTexture> {
        let mut recent = self.0.recent.borrow_mut();
        let position = recent.iter().position(|(kept, _)| kept == key)?;
        let entry = recent.remove(position)?;
        let texture = entry.1.clone();
        recent.push_front(entry);
        Some(texture)
    }

    fn keep(&self, key: ViewerRequestKey, texture: gtk::gdk::MemoryTexture) {
        let mut recent = self.0.recent.borrow_mut();
        recent.retain(|(kept, _)| *kept != key);
        recent.push_front((key, texture));
        // Always keep one entry, so a single oversized texture can still be
        // shown without the cache dropping it at once.
        let mut total: usize = recent
            .iter()
            .map(|(_, texture)| texture_bytes(texture))
            .sum();
        while recent.len() > DISPLAY_TEXTURE_CACHE_CAPACITY
            || (total > DISPLAY_TEXTURE_CACHE_BYTE_BUDGET && recent.len() > 1)
        {
            let Some((key, texture)) = recent.pop_back() else {
                break;
            };
            let bytes = texture_bytes(&texture);
            total = total.saturating_sub(bytes);
            viewer_trace(format!(
                "cache_evict uri={} bytes={bytes} remaining_entries={} remaining_bytes={total}",
                viewer_trace_uri(&key.pixels.path),
                recent.len(),
            ));
        }
    }

    fn native(&self, photo: &PhotoObject) -> Option<gtk::gdk::MemoryTexture> {
        let native = self.0.native.borrow();
        let (pixels, texture) = native.as_ref()?;
        (*pixels == PhotoPixels::of(photo)).then(|| texture.clone())
    }

    /// What the kept 1:1 pixels are of, whether or not still up to date.
    fn native_pixels(&self) -> Option<PhotoPixels> {
        self.0
            .native
            .borrow()
            .as_ref()
            .map(|(pixels, _)| pixels.clone())
    }

    fn keep_native(&self, pixels: PhotoPixels, texture: gtk::gdk::MemoryTexture) {
        self.0.native.replace(Some((pixels, texture)));
    }

    fn drop_native(&self) {
        self.0.native.replace(None);
    }

    /// The pane closed: keep only pictures of at most its Fit size, so
    /// reopening and navigation stay instant. Returns the bytes dropped.
    fn release_larger_than(&self, (fit_width, fit_height): (u32, u32)) -> usize {
        self.drop_native();
        let area = |width: u32, height: u32| u64::from(width) * u64::from(height);
        let mut released = 0;
        self.0.recent.borrow_mut().retain(|(key, texture)| {
            let larger = area(key.target_width, key.target_height) > area(fit_width, fit_height);
            if larger {
                released += texture_bytes(texture);
            }
            !larger
        });
        released
    }

    #[cfg(test)]
    fn kept(&self) -> Vec<ViewerRequestKey> {
        self.0
            .recent
            .borrow()
            .iter()
            .map(|(key, _)| key.clone())
            .collect()
    }

    #[cfg(test)]
    fn clear(&self) {
        self.0.recent.borrow_mut().clear();
    }
}
