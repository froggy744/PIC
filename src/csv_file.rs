//! **CSV file**: the one way PIC saves a CSV.
//!
//! [`save`] owns the format (UTF-8, every field quoted, CRLF rows, a header
//! first) and the safe replace: rows stream to a temporary file beside the
//! destination, which is renamed over it only when every row was written. A
//! failed export leaves the destination as it was and no partial file behind.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};

/// The rows of a CSV file being saved.
pub struct Rows {
    output: BufWriter<File>,
    columns: usize,
    count: usize,
}

impl Rows {
    /// Append one row; it must have as many fields as the header.
    pub fn push(&mut self, fields: &[&str]) -> Result<()> {
        debug_assert_eq!(fields.len(), self.columns, "a field per header column");
        write_row(&mut self.output, fields)?;
        self.count += 1;
        Ok(())
    }
}

/// Save `header` and the rows `fill` pushes to `destination`, replacing a
/// file already there. Returns the number of rows, the header not counted.
pub fn save(
    destination: &Path,
    header: &[&str],
    fill: impl FnOnce(&mut Rows) -> Result<()>,
) -> Result<usize> {
    let temporary = destination.with_file_name(format!(
        ".{}.{}.{}.tmp",
        destination
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let result = (|| -> Result<usize> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .with_context(|| format!("could not create {}", temporary.display()))?;
        let mut rows = Rows {
            output: BufWriter::new(file),
            columns: header.len(),
            count: 0,
        };
        write_row(&mut rows.output, header)?;
        fill(&mut rows)?;
        rows.output.flush()?;
        let count = rows.count;
        drop(rows);
        std::fs::rename(&temporary, destination)
            .with_context(|| format!("could not save {}", destination.display()))?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn write_row(output: &mut impl Write, fields: &[&str]) -> std::io::Result<()> {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            output.write_all(b",")?;
        }
        write!(output, "\"{}\"", field.replace('"', "\"\""))?;
    }
    output.write_all(b"\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_export_keeps_the_old_file_and_leaves_no_partial_one() {
        let root = std::env::temp_dir().join(format!("pic-csv-file-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let destination = root.join("out.csv");
        std::fs::write(&destination, "before").unwrap();
        let result = save(&destination, &["a"], |rows| {
            rows.push(&["1"])?;
            anyhow::bail!("the catalogue went away")
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&destination).unwrap(), "before");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
