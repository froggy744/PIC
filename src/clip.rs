//! Clips: the videos in the library. A clip is a photo row with a length
//! (`photos.clip_ms`), so dates, folders, albums, marks and search treat it
//! like any photo. This module holds what only a clip needs: its switches,
//! what its file says ([`details`]), its bytes wherever they are
//! ([`reader`]), a still picture of it ([`picture`]) and its player
//! ([`player`]).
//!
//! In the interface a clip is called a video.

use std::collections::HashSet;

use anyhow::Result;
use rusqlite::{params, Connection};

use crate::image_format::{self, DecoderKind};

pub mod details;
pub mod picture;
pub mod player;
pub mod reader;
pub mod stream;

/// Settings > File formats > Show videos.
const ENABLED_SETTING_KEY: &str = "videos-enabled";

/// The imported folders still to be searched for clips, as JSON.
const UNSEARCHED_SETTING_KEY: &str = "videos-unsearched-folders";

/// Why a clip's row is hidden (`photos.hidden_by`) while videos, or its file
/// type, are switched off.
const HIDDEN_BY: &str = "video";

pub fn is_clip(path: &str) -> bool {
    image_format::uses(path, DecoderKind::Video)
}

pub fn formats() -> impl Iterator<Item = &'static image_format::ImageFormat> {
    image_format::all()
        .iter()
        .filter(|format| format.decoder == DecoderKind::Video)
}

pub fn enabled(connection: &Connection) -> bool {
    crate::db::setting(connection, ENABLED_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
        == Some("true")
}

/// Turn videos on or off. Off hides the clips and keeps everything known of
/// them; on shows them again. Clips never seen need a scan.
pub fn set_enabled(connection: &Connection, on: bool) -> Result<()> {
    crate::db::set_setting(
        connection,
        ENABLED_SETTING_KEY,
        if on { "true" } else { "false" },
    )?;
    follow_switches(connection)?;
    Ok(())
}

/// Hide the clips whose type is switched off and show the others. Uses the
/// mark every photo query asks, so counts, albums and searches follow. Also
/// after each scan: the switches can change while it runs. True when a clip
/// was hidden or shown.
pub fn follow_switches(connection: &Connection) -> Result<bool> {
    let shown = image_format::enabled_ids(connection)?;
    let rows = connection
        .prepare(
            "SELECT id, path, trashed FROM photos
             WHERE clip_ms IS NOT NULL AND (trashed = 0 OR hidden_by = ?1)",
        )?
        .query_map([HIDDEN_BY], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(id, path, hidden)| (id, image_format::path_is_enabled_in(&shown, &path), hidden))
        .filter(|(_, show, hidden)| show == hidden)
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(false);
    }
    let transaction = crate::db::write(connection)?;
    for (id, show, _) in rows {
        if show {
            crate::db::unhide_photo(&transaction, id)?;
        } else {
            transaction.execute(
                "UPDATE photos SET trashed = 1, hidden_by = ?2 WHERE id = ?1",
                params![id, HIDDEN_BY],
            )?;
        }
    }
    transaction.commit()?;
    Ok(true)
}

/// The imported folders whose clips PIC still has to look for: kept with the
/// library, so a folder that is offline or that waits while PIC closes gets
/// its turn at the next start.
pub fn unsearched(connection: &Connection) -> Vec<String> {
    let saved = crate::db::setting(connection, UNSEARCHED_SETTING_KEY);
    saved
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub fn set_unsearched(connection: &Connection, folders: &[String]) -> Result<()> {
    let json = serde_json::to_string(folders)?;
    crate::db::set_setting(connection, UNSEARCHED_SETTING_KEY, &json)?;
    Ok(())
}

/// Clips of a type that was off are to be looked for in `folders`.
pub fn search_again(connection: &Connection, folders: &[String]) -> Result<()> {
    set_unsearched(connection, folders)?;
    crate::db::forget_unfinished_listings(connection)
}

/// The folders of [`unsearched`] to search now: those that can be reached. A
/// share whose search was cut short is left out, as it continues by itself
/// when PIC reopens.
pub fn to_search(connection: &Connection, library: &[crate::db::Folder]) -> Result<Vec<String>> {
    let mut folders = unsearched(connection);
    if folders.is_empty() || shown_types(connection) == 0 {
        return Ok(Vec::new());
    }
    let unfinished = crate::db::resumable_network_imports(connection)?;
    folders.retain(|waiting| {
        let reachable = library
            .iter()
            .any(|folder| folder.path == *waiting && folder.imported_root && folder.available);
        reachable && !unfinished.contains(waiting)
    });
    Ok(folders)
}

/// A scan of `folder` came to its end. One of a share that was cut short did
/// not.
pub fn searched(connection: &Connection, folder: &str) -> Result<()> {
    if crate::db::resumable_network_imports(connection)?
        .iter()
        .any(|unfinished| unfinished == folder)
    {
        return Ok(());
    }
    let mut folders = unsearched(connection);
    let before = folders.len();
    folders.retain(|waiting| waiting != folder);
    if folders.len() != before {
        set_unsearched(connection, &folders)?;
    }
    Ok(())
}

/// The video types shown, one bit each.
pub fn shown_types(connection: &Connection) -> u32 {
    formats().enumerate().fold(0, |types, (index, format)| {
        let shown = image_format::is_enabled(connection, format).unwrap_or(false);
        types | u32::from(shown) << index
    })
}

/// What a scan or an import takes, decided once per run.
pub struct Wanted {
    shown: HashSet<&'static str>,
}

impl Wanted {
    pub fn read(connection: &Connection) -> Self {
        Self {
            shown: image_format::enabled_ids(connection).unwrap_or_default(),
        }
    }

    /// For a worker without a connection of its own.
    pub fn of_open_library() -> Self {
        let connection = crate::db::active_database_path()
            .and_then(|database| crate::db::open_existing(&database));
        connection.map_or_else(
            |_| Self {
                shown: HashSet::new(),
            },
            |connection| Self::read(&connection),
        )
    }

    /// Whether to take this file. Photos always; a clip only while its type
    /// is switched on. Clips already in the library stay known either way,
    /// see [`Wanted::ignores`].
    pub fn takes(&self, path: &str, size: Option<i64>) -> bool {
        !is_clip(path)
            || (image_format::path_is_enabled_in(&self.shown, path) && plausible(path, size))
    }

    /// Whether a scan leaves this listed file alone: one it does not take and
    /// the library does not know. A known one stays listed, so it is not
    /// mistaken for a deleted file.
    pub fn ignores(&self, path: &str, size: Option<i64>, known: impl FnOnce() -> bool) -> bool {
        !self.takes(path, size) && !known()
    }
}

/// `.mts` is also the ending of TypeScript source files: a real AVCHD clip is
/// never this small.
fn plausible(path: &str, size: Option<i64>) -> bool {
    const SMALLEST_AVCHD: i64 = 1024 * 1024;
    !path.to_ascii_lowercase().ends_with(".mts") || size.is_none_or(|size| size >= SMALLEST_AVCHD)
}

/// A clip's length as shown on its badge: `0:07`, `12:30`, `1:02:03`.
/// Nothing while it is unknown.
pub fn length_text(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    // Rounded, but never "0:00".
    Some(clock_text(((ms + 500) / 1000).max(1)))
}

fn clock_text(seconds: i64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_reads_like_a_clock() {
        for (ms, text) in [
            (0, None),
            (-5, None),
            (80, Some("0:01")),
            (1_687, Some("0:02")),
            (59_600, Some("1:00")),
            (750_000, Some("12:30")),
            (3_723_000, Some("1:02:03")),
        ] {
            assert_eq!(length_text(ms).as_deref(), text, "{ms}");
        }
    }

    #[test]
    fn videos_are_off_at_first_and_hidden_ones_keep_their_marks() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(crate::db::SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO photos(id, path, clip_ms, rating) VALUES
               (1, '/a.mp4', 7000, 4), (2, '/b.mov', 0, 0), (3, '/c.jpg', NULL, 0);
             INSERT INTO photos(id, path, clip_ms, trashed, hidden_by) VALUES
               (4, '/d.mp4', 1, 1, 'trash');",
        )
        .unwrap();
        let shown = || {
            c.prepare("SELECT id FROM photos WHERE trashed = 0 ORDER BY id")
                .unwrap()
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let wanted = |path| Wanted::read(&c).takes(path, Some(5_000_000));
        assert!(!wanted("/new.mp4") && wanted("/new.jpg"));
        assert!(!Wanted::read(&c).ignores("/a.mp4", None, || true));

        follow_switches(&c).unwrap();
        assert_eq!(shown(), [3]);
        set_enabled(&c, true).unwrap();
        assert_eq!(shown(), [1, 2, 3], "one in the Trash stays there");
        assert!(wanted("/new.mp4"));

        let mov = image_format::for_path("x.mov").unwrap();
        image_format::set_enabled(&c, mov, false).unwrap();
        follow_switches(&c).unwrap();
        assert_eq!(shown(), [1, 3]);
        assert!(!wanted("/new.mov"));
        let rating: i64 = c
            .query_row("SELECT rating FROM photos WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rating, 4);
    }

    #[test]
    fn folders_wait_for_their_search_until_it_is_finished() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(crate::db::SCHEMA).unwrap();
        for root in ["/a", "nfs://nas/b", "/gone"] {
            crate::db::insert_folder(&c, root).unwrap();
        }
        c.execute_batch(
            "UPDATE folders SET imported_root = 1;
             INSERT INTO network_import_jobs(root, generation, status)
               VALUES ('nfs://nas/b', 1, 'waiting');",
        )
        .unwrap();
        let listed = "INSERT INTO network_import_dirs(root, path, state)
             VALUES ('nfs://nas/b', 'nfs://nas/b/2019', 'complete')";
        c.execute(listed, []).unwrap();
        search_again(&c, &["/a", "nfs://nas/b", "/gone"].map(String::from)).unwrap();
        let job = crate::db::start_network_job(&c, "nfs://nas/b", true).unwrap();
        assert!(!job.recovered, "its folders are listed again");
        crate::db::suspend_network_import(&c, "nfs://nas/b").unwrap();
        let mut library = crate::db::folder_rows(&c).unwrap();
        for folder in &mut library {
            folder.available = folder.path != "/gone";
        }
        assert!(to_search(&c, &library).unwrap().is_empty(), "videos off");
        set_enabled(&c, true).unwrap();
        // The one is offline, the share goes on by itself.
        assert_eq!(to_search(&c, &library).unwrap(), ["/a"]);

        searched(&c, "nfs://nas/b").unwrap();
        searched(&c, "/a").unwrap();
        assert_eq!(unsearched(&c), ["nfs://nas/b", "/gone"], "was cut short");
        c.execute("UPDATE network_import_jobs SET status = 'complete'", [])
            .unwrap();
        searched(&c, "nfs://nas/b").unwrap();
        assert_eq!(unsearched(&c), ["/gone"]);
    }

    #[test]
    fn a_typescript_file_is_not_a_clip() {
        assert!(!plausible("/src/index.mts", Some(4_000)));
        assert!(plausible("/dcim/00001.MTS", Some(40_000_000)));
        assert!(plausible("/small.mp4", Some(4_000)));
    }
}
