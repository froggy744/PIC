/// Highest magnification the continuous zoom paths allow, in native-image
/// terms. The InfoBar slider's right endpoint is this multiple of 1:1.
pub(crate) const LIGHTBOX_MAX_ZOOM_FACTOR: f64 = 2.0;

/// The **viewer zoom** (candidate 136): what the photo is shown at. Scales
/// are display pixels per pixel of the photo, so a zoom keeps its
/// magnification when the window, and with it Fit, changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewerZoom {
    /// The whole photo, never enlarged. Follows the window.
    Fit,
    /// A chosen scale, from the wheel, the keys or the slider.
    Scale(f64),
    /// The 1:1 mode: the photo's own pixels, from a full-size decode.
    Native,
}

impl ViewerZoom {
    /// The zoom for a requested scale: from Fit up to the maximum.
    fn at_scale(scale: f64, fit: f64) -> Self {
        if scale <= fit * 1.001 {
            Self::Fit
        } else {
            Self::Scale(scale.min(LIGHTBOX_MAX_ZOOM_FACTOR))
        }
    }

    /// One step of the wheel or a key, from what is on screen.
    fn stepped(self, factor: f64, fit: f64) -> Self {
        let shown = match self {
            Self::Fit => fit,
            Self::Scale(scale) => scale.max(fit),
            Self::Native => 1.0,
        };
        Self::at_scale(shown * factor, fit)
    }

    /// The scale the slider shows: 0 is Fit, 1 is 100%.
    fn reported(self, fit: f64) -> f64 {
        match self {
            Self::Fit => 0.0,
            Self::Scale(scale) => scale.max(fit),
            Self::Native => 1.0,
        }
    }

    /// The zoom the layout functions take: 0 is Fit, -1 is 1:1, anything
    /// else a multiple of Fit. A photo is never laid out smaller than Fit.
    fn layout(self, fit: f64) -> f64 {
        match self {
            Self::Fit => 0.0,
            Self::Scale(scale) => (scale / fit.max(f64::EPSILON)).max(1.0),
            Self::Native => -1.0,
        }
    }
}

/// Zooming. Every input (wheel, keys, slider, the 1:1 button, Compare) asks
/// here, so each one stops at Fit, leaves 1:1, keeps the point under the
/// pointer, asks for pixels of the new size and tells the slider and button.
impl ViewerPane {
    fn current_photo(&self) -> Option<PhotoObject> {
        self.photos.borrow().get(self.index.get()).cloned()
    }

    fn is_native(&self) -> bool {
        self.zoom.get() == ViewerZoom::Native
    }

    /// The scale Fit has for the photo in the pane now.
    fn fit_scale(&self) -> f64 {
        self.current_photo().map_or(1.0, |photo| {
            photo_fit_scale(&photo, &self.picture, &self.root)
        })
    }

    /// See [`ViewerZoom::layout`].
    fn layout_zoom(&self) -> f64 {
        self.zoom.get().layout(self.fit_scale())
    }

    /// See [`ViewerZoom::reported`].
    fn zoom_scale(&self) -> f64 {
        if self.photos.borrow().is_empty() {
            return 0.0;
        }
        self.zoom.get().reported(self.fit_scale())
    }

    fn tell_zoom(&self) {
        if let Some(told) = self.zoom_sync.borrow().as_ref() {
            told(self.zoom_scale());
        }
    }

    fn tell_one_to_one(&self, on: bool) {
        if let Some(told) = self.one_to_one_sync.borrow().as_ref() {
            told(on);
        }
    }

    fn cancel_zoom_render(&self) {
        if let Some(active) = self.zoom_render_lease.borrow_mut().take() {
            active.cancel();
        }
    }

    /// Another photo, or none, is about to be shown: Fit, from its start.
    fn reset_zoom(&self) {
        self.cancel_zoom_render();
        self.pending_one_to_one_anchor.set(None);
        self.picture.set_can_shrink(true);
        self.picture_viewport.set_cursor_from_name(None);
        reset_viewport(&self.picture_viewport);
        // First the state: the 1:1 button answers by asking for Fit.
        if self.zoom.replace(ViewerZoom::Fit) == ViewerZoom::Native {
            self.tell_one_to_one(false);
        }
        self.tell_zoom();
    }

    fn step_zoom(&self, factor: f64, source: &str) {
        self.show_zoom(
            self.zoom.get().stepped(factor, self.fit_scale()),
            true,
            source,
        );
    }

    /// `scale` as [`ViewerZoom::at_scale`] takes it. `tell` is false when the
    /// slider itself asks: an echo would fight the drag. The slider repeats
    /// its value while held still; a repeat does nothing.
    fn show_scale(&self, scale: f64, tell: bool, source: &str) {
        let zoom = ViewerZoom::at_scale(scale, self.fit_scale());
        if tell || zoom != self.zoom.get() {
            self.show_zoom(zoom, tell, source);
        }
    }

    /// Fit or a scale; 1:1 is [`ViewerPane::enter_native`]. One geometry
    /// write per call, laid out by GTK in the same frame.
    fn show_zoom(&self, zoom: ViewerZoom, tell: bool, source: &str) {
        debug_assert!(zoom != ViewerZoom::Native);
        let Some(photo) = self.current_photo().filter(|_| self.root.is_visible()) else {
            return;
        };
        let started = Instant::now();
        let anchor = capture_viewport_zoom_anchor(
            &self.picture,
            &self.picture_viewport,
            self.zoom_pointer.get(),
        );
        if self.zoom.replace(zoom) == ViewerZoom::Native {
            self.pending_one_to_one_anchor.set(None);
            self.picture.set_can_shrink(true);
            self.tell_one_to_one(false);
        }
        let fit = |zoom: f64| {
            fit_picture(
                &self.picture,
                std::slice::from_ref(&photo),
                0,
                self.root.width(),
                self.root.height(),
                zoom,
                source,
            );
        };
        if zoom == ViewerZoom::Fit {
            self.cancel_zoom_render();
            restore_fit_texture(
                &self.picture,
                &photo,
                &self.root,
                &self.display_texture_cache,
            );
            // A fitted photo never overflows: GTK has nothing to scroll and
            // centres it, so there is no scroll position to write.
            fit(0.0);
        } else {
            fit(self.layout_zoom());
            // Publish the matching scroll ranges before GTK's queued layout:
            // the anchor is clamped to the range, and a range that changes
            // later re-centres the photo.
            let (width, height) = self.picture.size_request();
            prime_viewport_for_picture_size(&self.picture_viewport, width, height);
            apply_viewport_zoom_anchor(&self.picture, &self.picture_viewport, anchor);
            self.ensure_zoom_texture(&photo);
        }
        zoom_trace(format!(
            "show_zoom source={source} zoom={zoom:?} fit={:.5} picture_req={:?} commit_us={}",
            self.fit_scale(),
            self.picture.size_request(),
            started.elapsed().as_micros(),
        ));
        trace_lightbox_after_paint(
            &self.root,
            &self.picture,
            &self.picture_viewport,
            "zoom_settled",
            None,
        );
        if tell {
            self.tell_zoom();
        }
    }

    /// Turn 1:1 on. Fit stays on screen, at its size, until the native
    /// pixels are there: at once when the pane still has them (true), else
    /// the caller has them decoded. A photo that fits whole stays at Fit.
    fn enter_native(&self) -> NativeZoom {
        let fits = self.current_photo().is_some_and(|photo| {
            photo_fits_lightbox(
                &photo,
                &self.picture,
                self.picture_viewport.width(),
                self.picture_viewport.height(),
                surface_scale(&self.picture_viewport),
            )
        });
        if fits {
            self.tell_one_to_one(false);
            return NativeZoom::PhotoFits;
        }
        let anchor = capture_viewport_zoom_anchor(
            &self.picture,
            &self.picture_viewport,
            self.zoom_pointer.get(),
        );
        self.pending_one_to_one_anchor.set(Some(anchor));
        self.cancel_zoom_render();
        self.zoom.set(ViewerZoom::Native);
        self.tell_one_to_one(true);
        self.tell_zoom();
        self.picture.set_can_shrink(true);
        self.picture_viewport.set_cursor_from_name(Some("grab"));

        let kept = self.current_photo().and_then(|photo| {
            self.native_texture
                .borrow()
                .as_ref()
                .filter(|cache| {
                    cache.path == photo.path()
                        && cache.mtime == photo.mtime()
                        && cache.size_bytes == photo.size_bytes()
                        && cache.rotation == photo.rotation()
                        && cache.edit_recipe == photo.edit_recipe()
                })
                .map(|cache| (photo, cache.texture.clone()))
        });
        let Some((photo, texture)) = kept else {
            return NativeZoom::NeedsPixels;
        };
        crate::photo_loading::set_active(&self.raw_loading_spinner, false);
        self.picture.set_paintable(Some(&texture));
        fit_centered_picture(
            &self.picture,
            &self.picture_viewport,
            std::slice::from_ref(&photo),
            0,
            self.root.width(),
            self.root.height(),
            -1.0,
            "one-to-one",
        );
        apply_viewport_zoom_anchor(&self.picture, &self.picture_viewport, anchor);
        self.pending_one_to_one_anchor.set(None);
        self.picture.queue_resize();
        self.picture_viewport.queue_resize();
        NativeZoom::Shown
    }

    /// Turn 1:1 off, always back to Fit. False when the Fit picture is gone
    /// and has to be decoded again.
    fn leave_native(&self) -> bool {
        crate::photo_loading::set_active(&self.raw_loading_spinner, false);
        self.reset_zoom();
        let Some(photo) = self.current_photo() else {
            return true;
        };
        let restored = restore_fit_texture(
            &self.picture,
            &photo,
            &self.root,
            &self.display_texture_cache,
        );
        fit_picture(
            &self.picture,
            std::slice::from_ref(&photo),
            0,
            self.root.width(),
            self.root.height(),
            0.0,
            "one-to-one-off",
        );
        self.picture.queue_resize();
        self.picture_viewport.queue_resize();
        restored
    }
}

/// What became of a request for 1:1.
enum NativeZoom {
    PhotoFits,
    Shown,
    NeedsPixels,
}

/// The scale Fit has for `photo`, shown in `picture` over the whole of `root`.
fn photo_fit_scale(photo: &PhotoObject, picture: &gtk::Picture, root: &gtk::Overlay) -> f64 {
    let (intrinsic_width, intrinsic_height) = picture_intrinsic_dimensions(picture);
    presentation_fit_scale(
        photo,
        root.width(),
        root.height(),
        intrinsic_width,
        intrinsic_height,
        surface_scale(picture),
    )
}

#[cfg(test)]
mod viewer_zoom_rules {
    use super::*;
    use ViewerZoom::*;

    #[test]
    fn a_zoom_runs_from_fit_to_twice_the_photo() {
        for (scale, fit, zoom) in [
            (0.0, 0.2, Fit),
            (0.2, 0.2, Fit),
            (0.1, 0.2, Fit),
            (0.5, 0.2, Scale(0.5)),
            (1.0, 0.2, Scale(1.0)),
            (9.0, 0.2, Scale(2.0)),
        ] {
            assert_eq!(
                ViewerZoom::at_scale(scale, fit),
                zoom,
                "{scale} at fit {fit}"
            );
        }
    }

    #[test]
    fn a_step_starts_from_what_is_on_screen() {
        assert_eq!(Fit.stepped(1.5, 0.25), Scale(0.375));
        assert_eq!(Fit.stepped(0.87, 0.25), Fit, "never smaller than Fit");
        assert_eq!(Native.stepped(1.12, 0.2), Scale(1.12));
        assert_eq!(Native.stepped(0.89, 0.2), Scale(0.89));
        assert_eq!(Scale(1.9).stepped(1.5, 0.2), Scale(2.0));
    }

    #[test]
    fn a_scale_keeps_its_size_when_the_window_changes() {
        // 80% in a small window (Fit 20%) and in a larger one (Fit 40%).
        assert_eq!(Scale(0.8).layout(0.2), 4.0);
        assert_eq!(Scale(0.8).layout(0.4), 2.0);
        assert_eq!(Scale(0.8).reported(0.4), 0.8);
        // The window outgrew it: as large as Fit, never smaller.
        assert_eq!(Scale(0.8).layout(1.0), 1.0);
        assert_eq!((Fit.layout(0.4), Native.layout(0.4)), (0.0, -1.0));
        assert_eq!((Fit.reported(0.4), Native.reported(0.4)), (0.0, 1.0));
    }
}
