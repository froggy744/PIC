//! Small pictures of saved collages for the Collages page. A preview is drawn
//! by the export, so it shows exactly what an export would, and is kept in the
//! cache under a name that changes with the collage and its photos.
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::Connection;

use super::model::{draft_from_json, CollageProject};
use super::render::{export, ExportFormat, ExportOptions};
use crate::db::CollageKey;
use crate::photo_object::PhotoObject;

const LONG_EDGE: u32 = 640;

/// One preview to draw; made on the main thread, drawn on a worker.
pub struct CollagePreview {
    project: CollageProject,
    /// Every preview this collage ever had starts with this.
    prefix: String,
    name: String,
}

impl CollagePreview {
    /// `None` when the project cannot be read or has no photos left.
    pub fn new(connection: &Connection, key: CollageKey, draft: &str) -> Option<Self> {
        let draft = draft_from_json(draft)?;
        let photos: Vec<PhotoObject> = (draft.items.iter())
            .filter_map(|item| crate::db::photo(connection, item.id).ok().flatten())
            .map(|photo| PhotoObject::from_photo(&photo))
            .collect();
        if photos.is_empty() {
            return None;
        }
        let project = CollageProject::from_draft(&draft, &photos);
        let library = hash(&connection.path().unwrap_or_default());
        let prefix = match key {
            CollageKey::Draft(id) => format!("{library:016x}-d{id}-"),
            CollageKey::Exported(id) => format!("{library:016x}-p{id}-"),
        };
        let name = format!("{prefix}{:016x}.jpg", hash(&format!("{project:?}")));
        Some(Self {
            project,
            prefix,
            name,
        })
    }

    /// The preview's file, drawn now when it is not in the cache. With an
    /// original offline, the last preview is better than none.
    pub fn file(&self) -> Result<PathBuf> {
        self.file_in(&directory()?)
    }

    /// The preview in the cache as it is, without drawing: the collage's
    /// own, or else its last one. The flag says whether it is up to date.
    pub fn stored(&self) -> (Option<PathBuf>, bool) {
        let Ok(directory) = directory() else {
            return (None, false);
        };
        let file = directory.join(&self.name);
        if file.is_file() {
            return (Some(file), true);
        }
        (self.older_in(&directory).pop(), false)
    }

    /// The previews this collage had before it changed.
    fn older_in(&self, directory: &Path) -> Vec<PathBuf> {
        (std::fs::read_dir(directory).into_iter().flatten().flatten())
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with(&self.prefix) && name.ends_with(".jpg")
            })
            .map(|entry| entry.path())
            .collect()
    }

    fn file_in(&self, directory: &Path) -> Result<PathBuf> {
        let file = directory.join(&self.name);
        if file.is_file() {
            return Ok(file);
        }
        std::fs::create_dir_all(directory)?;
        let partial = directory.join(format!("{}.{}", self.name, std::process::id()));
        let options = ExportOptions {
            max_edge: LONG_EDGE,
            format: ExportFormat::Jpeg,
            jpeg_quality: 88,
        };
        if let Err(error) = export(&self.project, &partial, &options, &Default::default()) {
            let _ = std::fs::remove_file(&partial);
            return self.older_in(directory).pop().ok_or(error);
        }
        for path in self.older_in(directory) {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&partial, &file)?;
        Ok(file)
    }
}

fn directory() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("could not determine the user's cache directory")?
        .join("pic-rs")
        .join("collages"))
}

fn hash(value: &impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_kept_until_its_collage_changes() {
        let directory = std::env::temp_dir().join(format!("pic-previews-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let photo = directory.join("photo.png");
        image::RgbImage::from_pixel(60, 40, image::Rgb([200, 30, 30]))
            .save(&photo)
            .unwrap();
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(crate::db::SCHEMA).unwrap();
        c.execute(
            "INSERT INTO photos(id,path,width,height) VALUES (1,?1,60,40)",
            [photo.to_string_lossy()],
        )
        .unwrap();
        let object = PhotoObject::from_photo(&crate::db::photo(&c, 1).unwrap().unwrap());
        let mut project = CollageProject::new(vec![object]);
        let preview = |project: &CollageProject| {
            let draft = super::super::model::draft_to_json(project);
            CollagePreview::new(&c, CollageKey::Draft(1), &draft).unwrap()
        };
        let cache = directory.join("cache");
        let first = preview(&project).file_in(&cache).unwrap();
        assert_eq!(preview(&project).file_in(&cache).unwrap(), first);
        assert_eq!(
            image::image_dimensions(&first)
                .unwrap()
                .0
                .max(image::image_dimensions(&first).unwrap().1),
            LONG_EDGE
        );

        project.background = super::super::model::Background::Black;
        let second = preview(&project).file_in(&cache).unwrap();
        assert_ne!(first, second);
        assert!(!first.exists(), "the old preview is gone");

        // The photo went offline: the last preview stays on screen.
        std::fs::remove_file(&photo).unwrap();
        project.seed += 1;
        project.spacing += 0.01;
        assert_eq!(preview(&project).file_in(&cache).unwrap(), second);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
