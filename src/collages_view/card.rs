//! What a card on the Collages page says. Pure.
use chrono::{DateTime, Local};

use crate::db::{draft_name, SavedCollage};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CardText {
    pub(super) title: String,
    pub(super) details: String,
}

/// An exported collage goes by its file name; one that was not by its date.
pub(super) fn card_text(collage: &SavedCollage, photos: usize) -> CardText {
    let date = DateTime::from_timestamp_millis(collage.updated_at)
        .map(|date| {
            let date = date.with_timezone(&Local);
            date.format("%-d %b %Y").to_string()
        })
        .unwrap_or_default();
    let photos = match photos {
        1 => "1 photo".to_owned(),
        count => format!("{count} photos"),
    };
    let name = (collage.picture.as_deref())
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    match name {
        Some(title) => CardText {
            title,
            details: format!("{photos}  ·  {date}"),
        },
        None => CardText {
            title: draft_name(collage.updated_at),
            details: format!("{photos}  ·  Not exported"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::CollageKey;
    use chrono::TimeZone;

    #[test]
    fn a_card_says_what_was_exported() {
        let noon = Local.with_ymd_and_hms(2026, 12, 30, 12, 0, 0).unwrap();
        let mut collage = SavedCollage {
            key: CollageKey::Draft(1),
            draft: String::new(),
            updated_at: noon.timestamp_millis(),
            picture: None,
        };
        let text = card_text(&collage, 1);
        assert_eq!(text.title, "Collage of 30 Dec 2026");
        assert_eq!(text.details, "1 photo  ·  Not exported");
        collage.picture = Some("/Pictures/family.jpg".into());
        let text = card_text(&collage, 9);
        assert_eq!(text.title, "family.jpg");
        assert_eq!(text.details, "9 photos  ·  30 Dec 2026");
    }
}
