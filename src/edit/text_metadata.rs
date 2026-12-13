//! Store the editable field template beside its resolved, render-ready caption.
use super::model::{EditRecipe, TextLayerSpec};
use crate::{db, infobar, photo_object::PhotoObject, window};
use gtk::prelude::*;
use gtk4 as gtk;
use std::rc::Rc;

pub(super) type Field = (&'static str, String);

fn fields(photo: &db::Photo, details: db::PhotoMetadata) -> Vec<Field> {
    let mut fields = Vec::new();
    let mut push = |label, value: Option<String>| {
        fields.push((
            label,
            value.filter(|s| !s.trim().is_empty()).unwrap_or_default(),
        ));
    };
    let exif = details.searchable;
    // Older catalogues only have taken_at. The scanner uses RFC3339 for
    // its file modification fallback, so don't call that a capture time.
    let taken = &photo.taken_at;
    let captured = exif.captured_at.as_deref().or_else(|| {
        taken
            .as_deref()
            .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
    });
    let stamp = captured.map(infobar::format_timestamp);
    let parts = stamp.as_deref().and_then(|s| s.split_once(", "));
    let date = parts.map(|(date, _)| date.to_owned()).or_else(|| {
        captured
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
            .map(|d| d.format("%d %b %Y").to_string())
    });
    push("Capture date", date);
    push("Capture time", parts.map(|(_, time)| time.to_owned()));
    push("Capture timestamp", parts.and(stamp.clone()));
    push(
        "Camera",
        photo.camera.as_deref().map(window::properties_camera_name),
    );
    push("Lens", details.lens);
    push(
        "Focal length",
        window::format_focal_length(photo.focal_length.unwrap_or_default()),
    );
    push(
        "Aperture",
        window::format_aperture(photo.aperture.unwrap_or_default()),
    );
    push(
        "Shutter speed",
        window::format_shutter_speed(photo.shutter_speed.unwrap_or_default()),
    );
    push(
        "ISO",
        photo.iso.filter(|n| *n > 0).map(|n| format!("ISO {n}")),
    );
    push(
        "Exposure bias",
        details.exposure_bias.and_then(window::format_exposure_bias),
    );
    push("White balance", exif.white_balance);
    push(
        "Flash",
        exif.flash
            .map(|fired| if fired { "Flash fired" } else { "No flash" }.to_owned()),
    );
    push("Filename", Some(crate::source::filename(&photo.path)));
    let (w, h) = (
        photo.width.unwrap_or_default(),
        photo.height.unwrap_or_default(),
    );
    push(
        "Dimensions",
        (w > 0 && h > 0).then(|| format!("{w} × {h} px")),
    );
    push(
        "File size",
        photo
            .size_bytes
            .filter(|n| *n > 0)
            .map(infobar::format_size),
    );
    push(
        "File modified",
        photo
            .mtime
            .filter(|n| *n > 0)
            .and_then(|n| chrono::DateTime::from_timestamp(n, 0))
            .map(|dt| infobar::format_timestamp(&dt.with_timezone(&chrono::Local).to_rfc3339())),
    );
    fields
}

pub(super) fn editor_fields(connection: &rusqlite::Connection, photo: &PhotoObject) -> Vec<Field> {
    let record = db::Photo {
        path: photo.path(),
        taken_at: photo.taken_at(),
        camera: photo.camera(),
        aperture: Some(photo.aperture()),
        iso: Some(photo.iso()),
        shutter_speed: Some(photo.shutter_speed()),
        focal_length: Some(photo.focal_length()),
        width: Some(photo.width()),
        height: Some(photo.height()),
        mtime: Some(photo.mtime()),
        size_bytes: Some(photo.size_bytes()),
        ..Default::default()
    };
    fields(
        &record,
        db::metadata::shooting_details(connection, photo.id()).unwrap_or_default(),
    )
}

// Expand only known fields, once. A filename containing braces is literal text.
pub(super) fn set_text(layer: &mut TextLayerSpec, source: &str, fields: &[Field]) {
    let mut rest = source;
    let mut rendered = String::new();
    let mut linked = false;
    while let Some((prefix, tail)) = rest.split_once("{{") {
        let Some((name, suffix)) = tail.split_once("}}") else {
            break;
        };
        rendered.push_str(prefix);
        if let Some((_, value)) = fields.iter().find(|(key, _)| *key == name) {
            rendered.push_str(value);
            linked = true;
        } else {
            rendered.push_str("{{");
            rendered.push_str(name);
            rendered.push_str("}}");
        }
        rest = suffix;
    }
    rendered.push_str(rest);
    layer.text = rendered;
    layer.template = linked.then(|| source.to_owned());
}

pub(crate) fn resolve_paste(
    connection: &rusqlite::Connection,
    photo: &db::Photo,
    recipe: String,
) -> String {
    if !recipe.contains("\"template\":") {
        return recipe;
    }
    let mut pasted = EditRecipe::decode(&recipe);
    let values = fields(
        photo,
        db::metadata::shooting_details(connection, photo.id).unwrap_or_default(),
    );
    for layer in &mut pasted.text_layers {
        if let Some(source) = layer.template.take() {
            set_text(layer, &source, &values);
        }
    }
    pasted.encode()
}

pub(super) fn attach(
    button: &gtk::MenuButton,
    fields: Rc<Vec<Field>>,
    insert: impl Fn(&str) + 'static,
) {
    let popover = gtk::Popover::new();
    button.set_popover(Some(&popover));
    let insert = Rc::new(insert);
    popover.connect_show(move |popover| {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for &(name, ref value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
            let row = gtk::Button::new();
            row.add_css_class("flat");
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            content.append(&gtk::Label::new(Some(name)));
            let preview = gtk::Label::new(Some(value));
            preview.set_hexpand(true);
            preview.set_xalign(1.0);
            preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
            preview.set_max_width_chars(26);
            preview.add_css_class("dim-label");
            content.append(&preview);
            row.set_child(Some(&content));
            row.set_tooltip_text(Some(value));
            let menu = popover.downgrade();
            let insert = insert.clone();
            row.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.popdown();
                    insert(&format!("{{{{{name}}}}}"));
                }
            });
            list.append(&row);
        }
        if list.first_child().is_none() {
            list.append(&gtk::Label::new(Some("No metadata available")));
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(340)
            .max_content_height(420)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        popover.set_child(Some(&scroll));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_fields_prefer_camera_time_and_keep_photographic_units() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(db::SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO photos(id,path,lens,exposure_bias) VALUES(1,'a.jpg','85mm',-0.3);
             INSERT INTO photo_metadata(photo_id,captured_at,white_balance,flash)
             VALUES(1,'2026-12-12 06-24-17','Auto',0);",
        )
        .unwrap();
        let photo = db::Photo {
            taken_at: Some("2026-12-13T16:00:00+02:00".into()),
            aperture: Some(2.8),
            iso: Some(200),
            shutter_speed: Some(0.004),
            focal_length: Some(85.0),
            ..Default::default()
        };
        let items = fields(&photo, db::metadata::shooting_details(&db, 1).unwrap());
        assert_eq!(
            &items[..3],
            &[
                ("Capture date", "12 Dec 2026".into()),
                ("Capture time", "06:24:17".into()),
                ("Capture timestamp", "12 Dec 2026, 06:24:17".into()),
            ]
        );
        for (name, value) in [
            ("Aperture", "f/2.8"),
            ("ISO", "ISO 200"),
            ("Shutter speed", "1/250 s"),
            ("Focal length", "85 mm"),
            ("Lens", "85mm"),
            ("Exposure bias", "-0.3 EV"),
            ("Flash", "No flash"),
            ("White balance", "Auto"),
        ] {
            assert!(items.contains(&(name, value.into())), "{name}");
        }
    }

    #[test]
    fn date_only_and_file_fallback_do_not_invent_capture_times() {
        let photo = db::Photo {
            path: "a.jpg".into(),
            taken_at: Some("2026-12-13T16:00:00+02:00".into()),
            ..Default::default()
        };
        assert_eq!(
            fields(&photo, Default::default())
                .into_iter()
                .filter(|(_, v)| !v.is_empty())
                .collect::<Vec<_>>(),
            [("Filename", "a.jpg".into())]
        );
        let photo = db::Photo {
            taken_at: Some("2026-12-13".into()),
            ..photo
        };
        assert_eq!(
            fields(&photo, Default::default())
                .into_iter()
                .filter(|(_, v)| !v.is_empty())
                .collect::<Vec<_>>(),
            [
                ("Capture date", "13 Dec 2026".into()),
                ("Filename", "a.jpg".into())
            ]
        );
    }

    #[test]
    fn paste_commands_resolve_each_destination_and_preserve_literal_text() {
        use crate::edit::model::{paste_all, paste_layers_only};
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(db::SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO photos(id,path,taken_at,iso) VALUES
             (1,'a.jpg','2026-12-12 16-34-10',200),
             (2,'b.jpg','2026-12-13 09-08-07',640),
             (3,'c.jpg',NULL,NULL);",
        )
        .unwrap();
        let photo = |id| db::photo(&db, id).unwrap().unwrap();
        let mut recipe = EditRecipe::default();
        let mut layer = TextLayerSpec::new_default();
        layer.bold = true;
        let source = "Taken at {{Capture time}} | {{ISO}} — {{Filename}}";
        set_text(&mut layer, source, &fields(&photo(1), Default::default()));
        assert_eq!(layer.text, "Taken at 16:34:10 | ISO 200 — a.jpg");
        recipe.text_layers.push(layer);
        let mut literal = TextLayerSpec::new_default();
        literal.text = "16:34:10".into();
        recipe.text_layers.push(literal);
        let clipboard = recipe.encode();
        for merged in [
            paste_all("", &clipboard, false),
            paste_layers_only("", &clipboard),
        ] {
            let pasted = resolve_paste(&db, &photo(2), merged);
            let layers = EditRecipe::decode(&pasted).text_layers;
            assert_eq!(layers[0].text, "Taken at 09:08:07 | ISO 640 — b.jpg");
            assert!(layers[0].bold);
            assert_eq!(layers[0].template.as_deref(), Some(source));
            assert_eq!(layers[1].text, "16:34:10");
            let missing = resolve_paste(&db, &photo(3), pasted);
            assert_eq!(
                EditRecipe::decode(&missing).text_layers[0].text,
                "Taken at  |  — c.jpg"
            );
            let restored = resolve_paste(&db, &photo(1), missing);
            assert_eq!(
                EditRecipe::decode(&restored).text_layers,
                recipe.text_layers
            );
        }
    }
}
