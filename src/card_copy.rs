//! Card copy: copying photos off a camera or SD card into a local folder.
//! No GTK; the import dialog starts it and shows what it reports.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};

use crate::edit::export_batch::publish_export;
use crate::operation_outcome::FileOutcome;

/// What to copy, and where to.
pub(crate) struct CardCopy {
    pub files: Vec<PathBuf>,
    pub destination: PathBuf,
    /// Leave out photos the destination already has, under any name.
    pub skip_duplicates: bool,
}

/// What became of one file: the copy's path when it was imported, the card's
/// otherwise.
#[derive(Debug)]
pub(crate) struct Copied {
    pub path: PathBuf,
    pub outcome: FileOutcome,
    pub reason: String,
    pub done: usize,
}

/// How a copy ended. Its photos are in the destination whatever else is set.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CopyEnd {
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Files were left because the user stopped the copy.
    pub stopped: bool,
    /// Files were left because no more could be written.
    pub gave_up: Option<String>,
}

/// Bytes compared at each end of two files before their whole content is.
const SAMPLE: u64 = 64 * 1024;

fn sample(path: &Path) -> std::io::Result<blake3::Hash> {
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let mut bytes = Vec::new();
    (&mut file).take(SAMPLE).read_to_end(&mut bytes)?;
    file.seek(SeekFrom::Start(length.saturating_sub(SAMPLE)))?;
    file.take(SAMPLE).read_to_end(&mut bytes)?;
    Ok(blake3::hash(&bytes))
}

fn same_content(one: &Path, other: &Path) -> std::io::Result<bool> {
    let mut one = BufReader::with_capacity(128 * 1024, std::fs::File::open(one)?);
    let mut other = BufReader::with_capacity(128 * 1024, std::fs::File::open(other)?);
    loop {
        let (left, right) = (one.fill_buf()?, other.fill_buf()?);
        if left.is_empty() || right.is_empty() {
            return Ok(left.is_empty() && right.is_empty());
        }
        let length = left.len().min(right.len());
        if left[..length] != right[..length] {
            return Ok(false);
        }
        one.consume(length);
        other.consume(length);
    }
}

/// The files in the import folder, by size, to find a photo that is there
/// under any name. Only files of one size are read, and each sample once.
struct Present(HashMap<u64, Vec<(PathBuf, Option<blake3::Hash>)>>);

impl Present {
    fn read(folder: &Path) -> std::io::Result<Self> {
        let mut present = Self(HashMap::new());
        for entry in std::fs::read_dir(folder)?.flatten() {
            if entry.path().extension().is_some_and(|end| end == PARTIAL) {
                continue;
            }
            present.add(entry.path());
        }
        Ok(present)
    }

    fn add(&mut self, path: PathBuf) {
        if let Some(file) = std::fs::metadata(&path).ok().filter(|file| file.is_file()) {
            self.0.entry(file.len()).or_default().push((path, None));
        }
    }

    fn has(&mut self, source: &Path) -> std::io::Result<bool> {
        let size = std::fs::metadata(source)?.len();
        let Some(files) = self.0.get_mut(&size) else {
            return Ok(false);
        };
        let wanted = sample(source)?;
        for (path, known) in files {
            if known.is_none() {
                *known = sample(path).ok();
            }
            if *known == Some(wanted) && same_content(source, path).unwrap_or(false) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Extension of a copy that is still being written.
const PARTIAL: &str = "pic-part";

/// Copy `source` into `folder` under its own name, or that name with the first
/// free number. The copy appears there whole or not at all, and never replaces
/// a file.
fn copy_whole(source: &Path, folder: &Path) -> Result<PathBuf> {
    let name = source.file_name().context("No filename")?;
    let mut partial_name = OsString::from(".");
    partial_name.push(name);
    partial_name.push(".");
    partial_name.push(PARTIAL);
    let partial = folder.join(partial_name);
    // Left by an import that was cut off.
    let _ = std::fs::remove_file(&partial);
    let copied = copy_through(source, &partial, folder);
    if copied.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    copied
}

fn copy_through(source: &Path, partial: &Path, folder: &Path) -> Result<PathBuf> {
    let expected = std::fs::metadata(source)?.len();
    let written = std::fs::copy(source, partial)?;
    anyhow::ensure!(written == expected, "Only part of the file could be read");
    let name = Path::new(source.file_name().context("No filename")?);
    for number in 0_u32.. {
        let target = folder.join(numbered(name, number));
        if target.symlink_metadata().is_ok() {
            continue;
        }
        match publish_export(partial, &target, false) {
            Ok(()) => return Ok(target),
            Err(_) if target.symlink_metadata().is_ok() => continue,
            // Some file systems (exFAT) can only rename the plain way.
            Err(_) => {
                std::fs::rename(partial, &target)?;
                return Ok(target);
            }
        }
    }
    anyhow::bail!("No free name in {}", folder.display())
}

/// `IMG_0001.JPG`, then `IMG_0001_1.JPG`, `IMG_0001_2.JPG`…
fn numbered(name: &Path, number: u32) -> OsString {
    if number == 0 {
        return name.as_os_str().to_owned();
    }
    let mut numbered = name.file_stem().unwrap_or(name.as_os_str()).to_owned();
    numbered.push(format!("_{number}"));
    if let Some(extension) = name.extension() {
        numbered.push(".");
        numbered.push(extension);
    }
    numbered
}

/// Why no further file can be written either, if so.
fn cannot_go_on(error: &anyhow::Error, folder: &Path) -> Option<String> {
    use std::io::ErrorKind;
    match error.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
        Some(ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => {
            Some("the disk is full".to_owned())
        }
        _ if !folder.is_dir() => Some("the import folder is gone".to_owned()),
        _ => None,
    }
}

impl CopyEnd {
    /// Whether the destination has photos the library should know. Photos
    /// skipped as duplicates count: they are there, catalogued or not.
    pub fn add_to_library(&self) -> bool {
        self.copied > 0 || (self.skipped > 0 && !self.stopped)
    }

    /// The end of the import, as the Activity row says it.
    pub fn message(&self) -> String {
        let mut counts = format!("{} copied", self.copied);
        if self.skipped > 0 {
            counts += &format!(", {} skipped", self.skipped);
        }
        if self.failed > 0 {
            counts += &format!(", {} failed", self.failed);
        }
        let start = match &self.gave_up {
            Some(reason) => format!("Import stopped — {reason} · {counts}"),
            None if self.stopped && !self.add_to_library() => return "Import cancelled".into(),
            None if self.stopped => format!("Import stopped — {counts}"),
            None if !self.add_to_library() => format!("Import failed — {counts}"),
            None => format!("Import copy complete — {counts}"),
        };
        if self.add_to_library() {
            format!("{start} · adding to library…")
        } else {
            start
        }
    }
}

impl CardCopy {
    /// Copy the files, one after the other, and report each. A file that cannot
    /// be copied is reported and the rest still are.
    pub fn run(self, stop: &AtomicBool, report: &mut dyn FnMut(Copied)) -> Result<CopyEnd> {
        std::fs::create_dir_all(&self.destination)
            .with_context(|| format!("Could not create {}", self.destination.display()))?;
        let mut present = self
            .skip_duplicates
            .then(|| Present::read(&self.destination))
            .transpose()
            .with_context(|| format!("Could not read {}", self.destination.display()))?;
        let mut end = CopyEnd::default();
        for (index, source) in self.files.into_iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                end.stopped = true;
                break;
            }
            // A file that cannot be compared is copied, or fails there.
            let duplicate = present
                .as_mut()
                .is_some_and(|present| present.has(&source).unwrap_or(false));
            let (path, outcome, reason) = if duplicate {
                end.skipped += 1;
                (source, FileOutcome::Skipped, "Duplicate".to_owned())
            } else {
                match copy_whole(&source, &self.destination) {
                    Ok(target) => {
                        end.copied += 1;
                        if let Some(present) = &mut present {
                            present.add(target.clone());
                        }
                        (target, FileOutcome::Imported, String::new())
                    }
                    Err(error) => {
                        end.failed += 1;
                        end.gave_up = cannot_go_on(&error, &self.destination);
                        (source, FileOutcome::Failed, format!("{error:#}"))
                    }
                }
            };
            report(Copied {
                path,
                outcome,
                reason,
                done: index + 1,
            });
            if end.gave_up.is_some() {
                break;
            }
        }
        Ok(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card and an import folder, removed again when dropped.
    struct Card(PathBuf);

    impl Card {
        fn new(name: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("pic-card-{name}-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn photo(&self, name: &str, content: &[u8]) -> PathBuf {
            let path = self.0.join("DCIM").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }

        fn import(&self, files: &[&PathBuf], skip_duplicates: bool) -> (CopyEnd, Vec<Copied>) {
            let mut reported = Vec::new();
            let end = CardCopy {
                files: files.iter().map(|path| path.to_path_buf()).collect(),
                destination: self.0.join("imports"),
                skip_duplicates,
            }
            .run(&AtomicBool::new(false), &mut |file| reported.push(file))
            .unwrap();
            (end, reported)
        }

        /// Name and content of everything in the import folder.
        fn imported(&self) -> Vec<(String, Vec<u8>)> {
            let mut files = std::fs::read_dir(self.0.join("imports"))
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    (
                        entry.file_name().into_string().unwrap(),
                        std::fs::read(entry.path()).unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            files.sort();
            files
        }
    }

    impl Drop for Card {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn file(name: &str, content: &[u8]) -> (String, Vec<u8>) {
        (name.into(), content.into())
    }

    #[test]
    fn importing_a_card_again_copies_nothing_twice() {
        let card = Card::new("again");
        // Two photos of one name, as cameras make in their next folder.
        let one = card.photo("100/IMG_0001.JPG", b"first");
        let two = card.photo("101/IMG_0001.JPG", b"other");
        assert_eq!(card.import(&[&one, &two], true).0.copied, 2);
        let after_one = card.imported();
        assert_eq!(
            after_one,
            [
                file("IMG_0001.JPG", b"first"),
                file("IMG_0001_1.JPG", b"other")
            ]
        );

        let (end, _) = card.import(&[&one, &two], true);

        assert_eq!((end.copied, end.skipped), (0, 2));
        assert_eq!(card.imported(), after_one);
    }

    #[test]
    fn a_photo_renamed_after_its_import_is_still_a_duplicate() {
        let card = Card::new("renamed");
        let photo = card.photo("100/IMG_0001.JPG", b"first");
        card.import(&[&photo], true);
        let imports = card.0.join("imports");
        std::fs::rename(imports.join("IMG_0001.JPG"), imports.join("beach.jpg")).unwrap();

        assert_eq!(card.import(&[&photo], true).0.skipped, 1);
        assert_eq!(card.imported(), [file("beach.jpg", b"first")]);
        // Asked to keep duplicates, it copies.
        assert_eq!(card.import(&[&photo], false).0.copied, 1);
    }

    #[test]
    fn one_bad_file_does_not_end_the_import() {
        let card = Card::new("bad");
        let first = card.photo("100/1.JPG", b"one");
        let gone = card.0.join("DCIM/100/2.JPG");
        let last = card.photo("100/3.JPG", b"three");

        let (end, reported) = card.import(&[&first, &gone, &last], true);

        assert_eq!((end.copied, end.failed), (2, 1));
        assert_eq!(
            card.imported(),
            [file("1.JPG", b"one"), file("3.JPG", b"three")]
        );
        assert_eq!(reported[1].path, gone);
        assert_eq!(reported[1].outcome, FileOutcome::Failed);
        assert_eq!(reported[2].done, 3);
    }

    #[test]
    fn files_of_one_size_that_differ_only_in_the_middle_are_both_copied() {
        let card = Card::new("middle");
        let mut content = vec![7_u8; 400 * 1024];
        let one = card.photo("100/1.NEF", &content);
        content[200 * 1024] = 8;
        let two = card.photo("100/2.NEF", &content);

        assert_eq!(card.import(&[&one, &two], true).0.copied, 2);
        assert_eq!(card.import(&[&one, &two], true).0.skipped, 2);
    }

    #[test]
    fn an_import_that_was_cut_off_leaves_nothing_that_looks_like_a_photo() {
        let card = Card::new("cut");
        let photo = card.photo("100/1.JPG", b"one");
        std::fs::create_dir_all(card.0.join("imports")).unwrap();
        let partial = card.0.join("imports/.1.JPG.pic-part");
        assert!(!crate::image_format::supported(&partial));
        std::fs::write(&partial, b"on").unwrap();

        assert_eq!(card.import(&[&photo], true).0.copied, 1);
        assert_eq!(card.imported(), [file("1.JPG", b"one")]);
    }

    #[test]
    fn whatever_was_copied_reaches_the_library() {
        let end = |copied, skipped, failed, stopped, gave_up: Option<&str>| CopyEnd {
            copied,
            skipped,
            failed,
            stopped,
            gave_up: gave_up.map(str::to_owned),
        };
        for (end, add, message) in [
            (
                end(3, 1, 0, false, None),
                true,
                "Import copy complete — 3 copied, 1 skipped · adding to library…",
            ),
            (
                end(3, 0, 2, false, None),
                true,
                "Import copy complete — 3 copied, 2 failed · adding to library…",
            ),
            (
                end(3, 0, 1, false, Some("the disk is full")),
                true,
                "Import stopped — the disk is full · 3 copied, 1 failed · adding to library…",
            ),
            (
                end(0, 4, 0, false, None),
                true,
                "Import copy complete — 0 copied, 4 skipped · adding to library…",
            ),
            (
                end(0, 0, 2, false, None),
                false,
                "Import failed — 0 copied, 2 failed",
            ),
            (
                end(1, 0, 0, true, None),
                true,
                "Import stopped — 1 copied · adding to library…",
            ),
            (end(0, 4, 0, true, None), false, "Import cancelled"),
        ] {
            assert_eq!(end.add_to_library(), add, "{end:?}");
            assert_eq!(end.message(), message);
        }
    }
}
