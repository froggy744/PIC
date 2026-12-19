//! **Metadata export**: one library's photo metadata as a CSV file, one row
//! per photo that is not in the trash.
//!
//! [`export`] works on any registered library, open or not. It reads the
//! catalogue through a read-only connection in one transaction, so the file
//! is one moment of the library even while a scan writes to it; the library
//! is never migrated and the photo files are never touched. Catalogues from
//! older versions of PIC may lack tables or columns: those cells stay blank.
//! Unknown values are blank too, never the 0 the catalogue stores for them.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};

/// Between several tags or albums in one cell.
const LIST_SEPARATOR: &str = "; ";

const HEADER: [&str; 22] = [
    "filename",
    "full_path",
    "file_type",
    "width",
    "height",
    "size_bytes",
    "date_taken",
    "camera",
    "lens",
    "aperture",
    "shutter_speed",
    "iso",
    "focal_length_mm",
    "exposure_bias_ev",
    "flash",
    "white_balance",
    "has_gps",
    "rating",
    "favorite",
    "tags",
    "note",
    "albums",
];

/// Write the metadata of every photo in `library` to `destination`. Returns
/// the number of photos written.
pub fn export(library: &Path, destination: &Path) -> Result<usize> {
    if let (Ok(source), Ok(target)) = (library.canonicalize(), destination.canonicalize()) {
        if source == target {
            bail!("the library database cannot be replaced by its export");
        }
    }
    let connection = Connection::open_with_flags(
        library,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("could not open {}", library.display()))?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    let snapshot = connection.unchecked_transaction()?;
    let albums = album_names(&snapshot)?;
    let sql = photo_query(&snapshot)?;
    crate::csv_file::save(destination, &HEADER, |output| {
        let mut statement = snapshot.prepare(&sql)?;
        let mut photos = statement.query([])?;
        while let Some(row) = photos.next()? {
            let id: i64 = row.get("id")?;
            let path: String = row.get("path")?;
            let filename = Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let text = |column: &str| -> rusqlite::Result<String> {
                Ok(row.get::<_, Option<String>>(column)?.unwrap_or_default())
            };
            let whole = |column: &str| -> rusqlite::Result<String> {
                Ok(row
                    .get::<_, Option<i64>>(column)?
                    .filter(|value| *value > 0)
                    .map(|value| value.to_string())
                    .unwrap_or_default())
            };
            let measure = |column: &str| -> rusqlite::Result<String> {
                Ok(row
                    .get::<_, Option<f64>>(column)?
                    .filter(|value| *value > 0.0)
                    .map(decimal)
                    .unwrap_or_default())
            };
            let yes_no = |column: &str| -> rusqlite::Result<&'static str> {
                Ok(match row.get::<_, Option<bool>>(column)? {
                    Some(true) => "yes",
                    Some(false) => "no",
                    None => "",
                })
            };
            let file_type = Some(text("file_type")?)
                .filter(|kind| !kind.is_empty())
                .unwrap_or_else(|| super::metadata::file_type(&path));
            // 0 EV is a real setting, so only a missing value is blank.
            let exposure_bias = row
                .get::<_, Option<f64>>("exposure_bias")?
                .map(decimal)
                .unwrap_or_default();
            let tags = serde_json::from_str::<Vec<String>>(&text("tags")?)
                .unwrap_or_default()
                .join(LIST_SEPARATOR);
            output.push(&[
                &filename,
                &path,
                &file_type,
                &whole("width")?,
                &whole("height")?,
                &whole("size_bytes")?,
                &date_time(&text("taken_at")?),
                &text("camera")?,
                &text("lens")?,
                &measure("aperture")?,
                &row.get::<_, Option<f64>>("shutter_speed")?
                    .filter(|value| *value > 0.0)
                    .map(shutter_speed)
                    .unwrap_or_default(),
                &whole("iso")?,
                &measure("focal_length")?,
                &exposure_bias,
                yes_no("flash")?,
                &text("white_balance")?,
                yes_no("gps")?,
                &row.get::<_, Option<i64>>("rating")?
                    .unwrap_or_default()
                    .to_string(),
                yes_no("favorite")?,
                &tags,
                &text("note")?,
                &albums
                    .get(&id)
                    .map(|names| names.join(LIST_SEPARATOR))
                    .unwrap_or_default(),
            ])?;
        }
        Ok(())
    })
}

/// Every exported column by name, `NULL` where this catalogue has none.
fn photo_query(connection: &Connection) -> Result<String> {
    let mut columns = vec!["p.id AS id".to_owned(), "p.path AS path".to_owned()];
    for name in [
        "width",
        "height",
        "size_bytes",
        "taken_at",
        "camera",
        "lens",
        "aperture",
        "shutter_speed",
        "iso",
        "focal_length",
        "exposure_bias",
        "rating",
        "favorite",
    ] {
        columns.push(if has_column(connection, "photos", name)? {
            format!("p.{name} AS {name}")
        } else {
            format!("NULL AS {name}")
        });
    }
    for (table, name) in [
        ("photo_metadata", "file_type"),
        ("photo_metadata", "flash"),
        ("photo_metadata", "white_balance"),
        ("photo_metadata", "gps"),
        ("scrapbook_details", "tags"),
        ("scrapbook_details", "note"),
    ] {
        columns.push(if has_column(connection, table, name)? {
            format!("(SELECT {name} FROM {table} WHERE photo_id = p.id) AS {name}")
        } else {
            format!("NULL AS {name}")
        });
    }
    Ok(format!(
        "SELECT {} FROM photos p WHERE p.trashed = 0 ORDER BY p.path",
        columns.join(", ")
    ))
}

/// The names of the albums each photo is in, A to Z, Smart Albums included.
fn album_names(connection: &Connection) -> Result<HashMap<i64, Vec<String>>> {
    let mut names: HashMap<i64, Vec<String>> = HashMap::new();
    if !has_column(connection, "albums", "name")? {
        return Ok(names);
    }
    let with_rules = has_column(connection, "albums", "rules")?;
    let albums = connection
        .prepare("SELECT id, name FROM albums ORDER BY name COLLATE NOCASE")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
    for (album, name) in albums {
        let (membership, args) = if with_rules {
            super::album_membership(connection, album, 1)?
        } else {
            // Before Smart Albums every album was manual.
            (
                "p.id IN (SELECT photo_id FROM album_photos WHERE album_id = ?1)".to_owned(),
                vec![album.into()],
            )
        };
        let mut statement = connection.prepare(&format!(
            "SELECT p.id FROM photos p WHERE p.trashed = 0 AND {membership}"
        ))?;
        let photos = statement.query_map(rusqlite::params_from_iter(args), |row| row.get(0))?;
        for photo in photos {
            names.entry(photo?).or_default().push(name.clone());
        }
    }
    Ok(names)
}

fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get(0),
    )?)
}

/// At most six decimals, without trailing zeros: "1.8", "-0.333333".
fn decimal(value: f64) -> String {
    trimmed(format!("{value:.6}"))
}

/// As a camera shows it: "1/640", and seconds for long exposures: "2.5".
/// Speeds between whole fractions, such as 0.4 s, are seconds too.
fn shutter_speed(seconds: f64) -> String {
    let fraction = (1.0 / seconds).round();
    if fraction >= 2.0 && (fraction * seconds - 1.0).abs() < 0.05 {
        format!("1/{fraction}")
    } else {
        trimmed(format!("{seconds:.1}"))
    }
}

fn trimmed(text: String) -> String {
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

/// The catalogue stores EXIF dates as `YYYY-MM-DD HH-MM-SS` and file dates
/// as RFC 3339; both become `YYYY-MM-DD HH:MM:SS` in local time. Anything
/// else is kept as it is.
fn date_time(stored: &str) -> String {
    let Some(start) = stored.get(..19) else {
        return stored.to_owned();
    };
    let digits_at =
        |range: std::ops::Range<usize>| start.as_bytes()[range].iter().all(u8::is_ascii_digit);
    if [0..4, 5..7, 8..10, 11..13, 14..16, 17..19]
        .into_iter()
        .all(digits_at)
    {
        format!(
            "{} {}:{}:{}",
            &start[..10],
            &start[11..13],
            &start[14..16],
            &start[17..19]
        )
    } else {
        stored.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_directory(label: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("pic-metadata-csv-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn a_library_exports_one_row_per_photo_with_tags_and_albums() {
        let directory = temporary_directory("full");
        let library = directory.join("library.db");
        let connection = crate::db::open(&library).unwrap();
        connection
            .execute_batch(
                r#"INSERT INTO photos(id, path, taken_at, camera, lens, aperture, shutter_speed, iso,
                     focal_length, exposure_bias, width, height, size_bytes, rating, favorite, trashed) VALUES
                   (1, '/p/a "one".nef', '2019-05-01 10-20-30', 'Nikon Z 5', '50mm', 1.8, 0.00003125, 200,
                     50, 0, 6016, 4016, 1000, 5, 1, 0),
                   (2, '/p/b.jpg', '2021-02-03T08:00:00+02:00', NULL, NULL, 0, 0, 0,
                     0, NULL, NULL, NULL, 20, 0, 0, 0),
                   (3, '/p/c.jpg', NULL, NULL, NULL, 0, 0, 0, 0, NULL, 1, 1, 1, 5, 1, 1);
                   INSERT INTO photo_metadata(photo_id, file_type, flash, white_balance, gps)
                     VALUES (1, 'RAW', 0, 'Auto', 1);
                   INSERT INTO scrapbook_details(photo_id, tags, note)
                     VALUES (1, '["Holiday","Sea"]', 'Café, at noon');
                   INSERT INTO albums(id, name, rules) VALUES
                     (1, 'trip', NULL), (2, 'Best', '{"rating":"5"}');
                   INSERT INTO album_photos(album_id, photo_id) VALUES (1, 1), (1, 3);"#,
            )
            .unwrap();
        let destination = directory.join("out.csv");
        assert_eq!(export(&library, &destination).unwrap(), 2);
        let text = std::fs::read_to_string(&destination).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "header and two photos, no trash");
        assert_eq!(lines[0], format!("\"{}\"", HEADER.join("\",\"")));
        assert_eq!(
            lines[1],
            r#""a ""one"".nef","/p/a ""one"".nef","RAW","6016","4016","1000","2019-05-01 10:20:30","Nikon Z 5","50mm","1.8","1/32000","200","50","0","no","Auto","yes","5","yes","Holiday; Sea","Café, at noon","Best; trip""#
        );
        assert_eq!(
            lines[2],
            r#""b.jpg","/p/b.jpg","JPEG","","","20","2021-02-03 08:00:00","","","","","","","","","","","0","no","","","""#
        );

        assert!(export(&library, &library).is_err());
        assert!(
            crate::db::open_existing(&library).is_ok(),
            "still a library"
        );
        drop(connection);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn shutter_speeds_read_as_on_the_camera() {
        for (seconds, shown) in [
            (0.0005, "1/2000"),
            (0.0015625, "1/640"),
            (0.001563, "1/640"),
            (1.0 / 3.0, "1/3"),
            (0.4, "0.4"),
            (0.5, "1/2"),
            (1.0, "1"),
            (2.5, "2.5"),
            (30.0, "30"),
        ] {
            assert_eq!(shutter_speed(seconds), shown);
        }
    }

    #[test]
    fn a_catalogue_from_an_older_pic_exports_what_it_has() {
        let directory = temporary_directory("old");
        let library = directory.join("old.db");
        let connection = Connection::open(&library).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE photos(id INTEGER PRIMARY KEY, path TEXT, camera TEXT, trashed BOOLEAN DEFAULT 0);
                 CREATE TABLE albums(id INTEGER PRIMARY KEY, name TEXT);
                 CREATE TABLE album_photos(album_id INTEGER, photo_id INTEGER);
                 INSERT INTO photos(id, path, camera) VALUES (1, '/p/a.jpg', 'Canon');
                 INSERT INTO albums VALUES (1, 'Trip');
                 INSERT INTO album_photos VALUES (1, 1);",
            )
            .unwrap();
        let destination = directory.join("out.csv");
        assert_eq!(export(&library, &destination).unwrap(), 1);
        let text = std::fs::read_to_string(&destination).unwrap();
        assert!(text.contains("\"Canon\"") && text.contains("\"Trip\""));
        assert!(
            !has_column(&connection, "photos", "rating").unwrap(),
            "the library is not migrated"
        );
        drop(connection);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
