//! The window's own background behind the viewer and Compare.
//!
//! Both cover the photo grid, so they need a background, but a theme whose
//! light falls over the whole window (Studio Colours) cannot give them one
//! that meets the window's at every size. This layer paints that very
//! background, in place. Only for themes that define `pic_page_light`; the
//! viewer and Compare are then see-through.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PageLight;

    #[glib::object_subclass]
    impl ObjectSubclass for PageLight {
        const NAME: &'static str = "PicPageLight";
        type Type = super::PageLight;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for PageLight {}

    impl WidgetImpl for PageLight {
        #[allow(deprecated)] // Painting another widget's CSS has no replacement.
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let light = self.obj();
            if light
                .style_context()
                .lookup_color("pic_page_light")
                .is_none()
            {
                return;
            }
            let Some(window) = light.root() else {
                return;
            };
            let origin = gtk::graphene::Point::new(0.0, 0.0);
            let Some(place) = light.compute_point(&window, &origin) else {
                return;
            };
            let (width, height) = (light.width() as f32, light.height() as f32);
            snapshot.push_clip(&gtk::graphene::Rect::new(0.0, 0.0, width, height));
            snapshot.save();
            snapshot.translate(&gtk::graphene::Point::new(-place.x(), -place.y()));
            snapshot.render_background(
                &window.style_context(),
                0.0,
                0.0,
                f64::from(window.width()),
                f64::from(window.height()),
            );
            snapshot.restore();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct PageLight(ObjectSubclass<imp::PageLight>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PageLight {
    /// Shown while one of `covers` is, and fading with it.
    pub(super) fn behind(covers: [&gtk::Widget; 2]) -> Self {
        let light: Self = glib::Object::new();
        light.set_can_target(false);
        light.set_visible(false);
        let follow = {
            let light = light.downgrade();
            let covers = covers.map(|cover| cover.downgrade());
            move || {
                let Some(light) = light.upgrade() else {
                    return;
                };
                let strongest = covers
                    .iter()
                    .filter_map(|cover| cover.upgrade())
                    .filter(|cover| cover.is_visible())
                    .map(|cover| cover.opacity())
                    .reduce(f64::max);
                light.set_visible(strongest.is_some());
                light.set_opacity(strongest.unwrap_or(1.0));
            }
        };
        for cover in covers {
            for property in ["visible", "opacity"] {
                let follow = follow.clone();
                cover.connect_notify_local(Some(property), move |_, _| follow());
            }
        }
        let weak = light.downgrade();
        super::theme::on_theme_applied(move || {
            let Some(light) = weak.upgrade() else {
                return false;
            };
            light.queue_draw();
            true
        });
        light
    }
}
