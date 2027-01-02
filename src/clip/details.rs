//! Clip details: when a clip was filmed, how long it is and its size as
//! displayed. MP4, MOV and 3GP are read here, from their index only, so a
//! clip on a share costs a few short reads. Other containers are opened with
//! the player's decoder ([`super::picture::inspect`]).

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

use super::reader::ReadAt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// The date inside the file.
    pub filmed: Option<DateTime<Utc>>,
    pub length_ms: i64,
    /// As displayed: a clip stored turned has these swapped back.
    pub width: u32,
    pub height: u32,
}

/// When the clip was taken, in the form EXIF dates have in the library, so
/// clips and photos sort together: the date inside the file, else one in its
/// name, else the file's own.
pub fn taken_at(details: &Details, name: &str, mtime: Option<i64>) -> Option<String> {
    let local = details
        .filmed
        .filter(|date| plausible(date, Utc::now()))
        .map(|date| date.with_timezone(&Local).naive_local())
        .or_else(|| date_in_name(name))
        .or_else(|| {
            let date = Local.timestamp_opt(mtime?, 0).single()?;
            Some(date.naive_local())
        })?;
    Some(local.format("%Y-%m-%d %H-%M-%S").to_string())
}

/// A date in a file name: `20160123_081659`, `VID-20200327-WA0001`,
/// `2019-12-15 20.41.23`. Noon when it has no time.
fn date_in_name(name: &str) -> Option<NaiveDateTime> {
    let bytes = name.as_bytes();
    let separator = |byte: u8| matches!(byte, b'-' | b'_' | b'.' | b' ' | b':' | b'T');
    // `count` digits at `at`, with at most one separator before them.
    let digits = |at: usize, count: usize, may_separate: bool| -> Option<(u32, usize)> {
        let at = at + usize::from(may_separate && bytes.get(at).copied().is_some_and(separator));
        let text = name.get(at..at + count)?;
        let digits = text.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| Some((text.parse().ok()?, at + count)))?
    };
    (0..bytes.len())
        .filter(|&at| at == 0 || !bytes[at - 1].is_ascii_digit())
        .find_map(|at| {
            let (year, next) = digits(at, 4, false)?;
            let (month, next) = digits(next, 2, true)?;
            let (day, next) = digits(next, 2, true)?;
            if !(1990..=2100).contains(&year) {
                return None;
            }
            let date = NaiveDate::from_ymd_opt(year as i32, month, day)?;
            let time = (|| {
                let (hour, next) = digits(next, 2, true)?;
                let (minute, next) = digits(next, 2, true)?;
                let (second, _) = digits(next, 2, true)?;
                chrono::NaiveTime::from_hms_opt(hour, minute, second)
            })();
            // More digits right after the day are some other number.
            if time.is_none() && bytes.get(next).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            let noon = chrono::NaiveTime::from_hms_opt(12, 0, 0)?;
            Some(date.and_time(time.unwrap_or(noon)))
        })
}

/// Seconds from 1904, where MP4 counts from, to 1970.
const MP4_EPOCH: i64 = 2_082_844_800;
/// A larger index than any real clip has.
const LARGEST_INDEX: u64 = 64 * 1024 * 1024;

/// Read an MP4, MOV or 3GP file's details.
pub fn read_mp4(file: &mut dyn ReadAt) -> Result<Details> {
    let size = file.size();
    let mut at = 0;
    while at + 8 <= size {
        let head = file.read_at(at, 16)?;
        let (kind, header, length) = atom(&head, size - at).context("damaged video file")?;
        if kind == *b"moov" {
            anyhow::ensure!(length <= LARGEST_INDEX, "damaged video index");
            let index = file.read_at(at + header, (length - header) as usize)?;
            anyhow::ensure!(
                index.len() as u64 == length - header,
                "the video file is not complete"
            );
            return from_index(&index).context("no picture in this video file");
        }
        at += length;
    }
    anyhow::bail!("no video index: the recording was not finished")
}

/// An atom's type, header size and whole size.
fn atom(head: &[u8], left: u64) -> Option<([u8; 4], u64, u64)> {
    let short = u32::from_be_bytes(head.get(..4)?.try_into().ok()?);
    let kind: [u8; 4] = head.get(4..8)?.try_into().ok()?;
    let (header, length) = match short {
        0 => (8, left),
        1 => (16, u64::from_be_bytes(head.get(8..16)?.try_into().ok()?)),
        length => (8, u64::from(length)),
    };
    (length >= header && length <= left).then_some((kind, header, length))
}

/// The atoms in `data`, as type and contents.
fn atoms(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let (kind, header, length) = atom(rest, rest.len() as u64)?;
        let contents = &rest[header as usize..length as usize];
        rest = &rest[length as usize..];
        Some((kind, contents))
    })
}

fn find<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    atoms(data)
        .find(|(found, _)| found == kind)
        .map(|(_, contents)| contents)
}

fn be(data: &[u8], at: usize, bytes: usize) -> Option<u64> {
    let value = data.get(at..at + bytes)?;
    Some(
        value
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte)),
    )
}

fn from_index(index: &[u8]) -> Option<Details> {
    let movie = find(index, b"mvhd")?;
    // Version 1 has 64-bit times.
    let wide = *movie.first()? == 1;
    let (created, scale, length) = if wide {
        (be(movie, 4, 8)?, be(movie, 20, 4)?, be(movie, 24, 8)?)
    } else {
        (be(movie, 4, 4)?, be(movie, 12, 4)?, be(movie, 16, 4)?)
    };
    let (width, height) = atoms(index)
        .filter(|(kind, _)| kind == b"trak")
        .filter(|(_, track)| {
            find(track, b"mdia")
                .and_then(|media| find(media, b"hdlr"))
                .is_some_and(|handler| handler.get(8..12) == Some(b"vide"))
        })
        .find_map(|(_, track)| displayed_size(find(track, b"tkhd")?))?;
    Some(Details {
        filmed: filmed(created as i64, Utc::now()),
        length_ms: (length as i128 * 1000)
            .checked_div(i128::from(scale))
            .and_then(|ms| i64::try_from(ms).ok())
            .unwrap_or(0),
        width,
        height,
    })
}

/// A track's size after the turn its header asks for.
fn displayed_size(header: &[u8]) -> Option<(u32, u32)> {
    let matrix = if *header.first()? == 1 { 52 } else { 40 };
    let part = |index: usize| Some(be(header, matrix + index * 4, 4)? as u32 as i32);
    let (width, height) = (
        (be(header, matrix + 36, 4)? >> 16) as u32,
        (be(header, matrix + 40, 4)? >> 16) as u32,
    );
    if width == 0 || height == 0 {
        return None;
    }
    let turned = part(0)? == 0 && part(1)? != 0;
    Some(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

/// The date of an MP4 header. Empty ones are zero, and some phones count
/// from 1970 instead of 1904.
fn filmed(created: i64, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    [created - MP4_EPOCH, created]
        .into_iter()
        .filter_map(|seconds| Utc.timestamp_opt(seconds, 0).single())
        .find(|date| plausible(date, now))
}

/// Other dates are empty or wrong ones.
fn plausible(date: &DateTime<Utc>, now: DateTime<Utc>) -> bool {
    *date >= Utc.with_ymd_and_hms(1990, 1, 1, 0, 0, 0).unwrap()
        && *date <= now + chrono::Duration::days(2)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
        let mut atom = ((contents.len() + 8) as u32).to_be_bytes().to_vec();
        atom.extend_from_slice(kind);
        atom.extend_from_slice(contents);
        atom
    }

    /// The index of a 1920x1080 clip of 9.771 s; `turned` as phones store
    /// an upright one. Its sound track comes first.
    fn index(created: u32, turned: bool) -> Vec<u8> {
        let mut movie = vec![0; 4];
        for value in [created, 0, 1000, 9771] {
            movie.extend_from_slice(&value.to_be_bytes());
        }
        let one = 0x1_0000_i32;
        let matrix = if turned {
            [0, one, 0, -one]
        } else {
            [one, 0, 0, one]
        };
        let mut track = vec![0; 40];
        for value in [
            matrix[0],
            matrix[1],
            0,
            matrix[2],
            matrix[3],
            0,
            0,
            0,
            0x4000_0000,
        ] {
            track.extend_from_slice(&value.to_be_bytes());
        }
        for value in [1920_u32 << 16, 1080 << 16] {
            track.extend_from_slice(&value.to_be_bytes());
        }
        let media = |kind: &[u8; 4]| {
            let mut handler = vec![0; 8];
            handler.extend_from_slice(kind);
            boxed(b"mdia", &boxed(b"hdlr", &handler))
        };
        let mut moov = boxed(b"mvhd", &movie);
        let sound = [boxed(b"tkhd", &[0; 84]), media(b"soun")].concat();
        moov.extend(boxed(b"trak", &sound));
        moov.extend(boxed(
            b"trak",
            &[boxed(b"tkhd", &track), media(b"vide")].concat(),
        ));
        moov
    }

    /// A small file PIC reads as an upright video of 9.771 s.
    pub(crate) fn small_mp4() -> Vec<u8> {
        let created = (1_577_837_850 + MP4_EPOCH) as u32;
        [
            boxed(b"ftyp", b"mp42"),
            boxed(b"mdat", &[7; 5000]),
            boxed(b"moov", &index(created, true)),
        ]
        .concat()
    }

    #[test]
    fn an_mp4_says_when_how_long_and_how_large_it_is() {
        // 2020-01-01 00:17:30 UTC, counted from 1904.
        let created = (1_577_837_850 + MP4_EPOCH) as u32;
        for (turned, size) in [(false, (1920, 1080)), (true, (1080, 1920))] {
            // The index stands after the pictures, as phones write it.
            let mut file = boxed(b"ftyp", b"mp42");
            file.extend(boxed(b"mdat", &[7; 5000]));
            file.extend(boxed(b"moov", &index(created, turned)));
            let details = read_mp4(&mut file).unwrap();
            assert_eq!((details.width, details.height), size);
            assert_eq!(details.length_ms, 9771);
            assert_eq!(details.filmed.unwrap().timestamp(), 1_577_837_850);
        }
        let mut cut_off = boxed(b"mdat", &[7; 50]);
        assert!(read_mp4(&mut cut_off).is_err());
        assert!(read_mp4(&mut b"<html>not a video".to_vec()).is_err());
    }

    #[test]
    fn an_empty_or_impossible_date_inside_is_none() {
        let now = Utc.with_ymd_and_hms(2027, 1, 2, 0, 0, 0).unwrap();
        let at = |date: i64| filmed(date, now).map(|date| date.timestamp());
        assert_eq!(at(0), None);
        assert_eq!(at(1_577_837_850 + MP4_EPOCH), Some(1_577_837_850));
        assert_eq!(at(1_577_837_850), Some(1_577_837_850), "counted from 1970");
        assert_eq!(at(4_000_000_000), None, "in the future");
    }

    #[test]
    fn a_date_in_the_name_is_found() {
        for (name, date) in [
            ("20160123_081659.mp4", Some("2016-01-23 08:16:59")),
            ("VID_20200327_085259.mp4", Some("2020-03-27 08:52:59")),
            ("VID-20200327-WA0001.mp4", Some("2020-03-27 12:00:00")),
            ("2019-12-15 20.41.23.mov", Some("2019-12-15 20:41:23")),
            ("trailer-pjh-720p.mp4", None),
            ("20209999_000000.mp4", None),
            ("1234567890123.mp4", None),
            ("2020032712345.mp4", None),
        ] {
            let found = date_in_name(name).map(|date| date.to_string());
            assert_eq!(found.as_deref(), date, "{name}");
        }
    }

    #[test]
    fn the_date_inside_wins_over_the_name_and_the_file() {
        let inside = Details {
            filmed: Utc.timestamp_opt(1_577_837_850, 0).single(),
            ..Default::default()
        };
        let none = Details::default();
        let year =
            |details, name| taken_at(details, name, Some(1_700_000_000)).unwrap()[..4].to_owned();
        assert_eq!(year(&inside, "20160123_081659.mp4"), "2020");
        assert_eq!(year(&none, "20160123_081659.mp4"), "2016");
        assert_eq!(year(&none, "clip.mp4"), "2023");
        assert_eq!(taken_at(&none, "clip.mp4", None), None);
        // GStreamer's reading of the empty date of some MKV files.
        let empty = Details {
            filmed: Utc.with_ymd_and_hms(1739, 9, 23, 0, 12, 43).single(),
            ..Default::default()
        };
        assert_eq!(year(&empty, "clip.mkv"), "2023");
    }
}
