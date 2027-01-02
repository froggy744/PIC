//! Photo metadata: what PIC reads from a photo's file (date, camera, lens,
//! exposure, display size), for local files and, in bounded reads, on network
//! shares. No pixels are decoded where a header is enough.
use std::fs;
use std::io::{BufReader, Cursor};

use anyhow::Result;
use chrono::{Local, TimeZone};
use exif::{In, Reader as ExifReader, Tag, Value};

use crate::db::{self, PhotoMetadata};

mod network_raw;

pub(crate) fn read_metadata(path: &str, attributes: &gio::FileInfo) -> Result<PhotoMetadata> {
    let mtime = attributes
        .modification_date_time()
        .map(|time| time.to_unix());
    if crate::clip::is_clip(path) {
        return clip_metadata(path, attributes.size(), mtime);
    }
    let mut network_orientation = None;
    let network = network_exif(path)?;
    let (width, height, exif) = if let Some((width, height, exif, orientation)) = network {
        network_orientation = orientation;
        (width, height, exif)
    } else if crate::image_format::uses(path, crate::image_format::DecoderKind::Raw) {
        // Prefer the cheap EXIF dimensions, then ask the RAW decoder for its
        // metadata-only image geometry. PixelX/YDimension are missing from
        // many DNG and NEF containers.
        let local = crate::source::materialize(path)?;
        let exif = fs::File::open(local)
            .ok()
            .and_then(|file| read_exif(&mut BufReader::new(file)));
        let exif_width = exif
            .as_ref()
            .and_then(|data| exif_u32(data, Tag::PixelXDimension));
        let exif_height = exif
            .as_ref()
            .and_then(|data| exif_u32(data, Tag::PixelYDimension));
        let raw_dimensions = if exif_width.is_none() || exif_height.is_none() {
            match crate::thumbnail::dimensions(path, &[]) {
                Ok(dimensions) => Some(dimensions),
                Err(error) if error.is::<crate::thumbnail::RawlerPanic>() => return Err(error),
                Err(_) => None,
            }
        } else {
            None
        };
        let width = exif_width.or_else(|| raw_dimensions.map(|(width, _)| width));
        let height = exif_height.or_else(|| raw_dimensions.map(|(_, height)| height));
        (width, height, exif)
    } else {
        let bytes = crate::source::read(path)?;
        // image-rs does not decode every HEIF variant. Keep the record when
        // dimensions are unavailable; thumbnail generation will report a
        // per-file failure without aborting the rest of the scan.
        let dimensions = crate::thumbnail::dimensions(path, &bytes).ok();
        let exif = exif_from_bytes(&bytes);
        (
            dimensions.map(|(width, _)| width),
            dimensions.map(|(_, height)| height),
            exif,
        )
    };
    let taken_at = exif.as_ref().and_then(exif_date).or_else(|| {
        mtime.and_then(|seconds| {
            Local
                .timestamp_opt(seconds, 0)
                .single()
                .map(|date| date.to_rfc3339())
        })
    });
    let camera = exif.as_ref().and_then(|data| {
        let make = data.get_field(Tag::Make, In::PRIMARY).and_then(field_text);
        let model = data.get_field(Tag::Model, In::PRIMARY).and_then(field_text);
        match (make, model) {
            (Some(make), Some(model)) if model.starts_with(&make) => Some(model),
            (Some(make), Some(model)) => Some(format!("{make} {model}")),
            (Some(make), None) => Some(make),
            (None, Some(model)) => Some(model),
            _ => None,
        }
    });
    let aperture = exif.as_ref().and_then(exif_aperture);
    let lens = exif
        .as_ref()
        .and_then(|data| exif_text(data, Tag::LensModel));
    let shutter_speed = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::ExposureTime))
        .filter(|value| *value > 0.0);
    let iso = exif.as_ref().and_then(exif_iso);
    let focal_length = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::FocalLength))
        .filter(|value| *value > 0.0);
    let exposure_bias = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::ExposureBiasValue));
    // image-rs/rawler report stored sensor axes, while the viewer applies the
    // EXIF orientation to decoded pixels. Persist display-oriented dimensions
    // so the shared-element destination has the same aspect ratio before and
    // after a RAW/JPEG decode completes.
    let (width, height) = display_oriented_dimensions(
        width,
        height,
        exif.as_ref()
            .and_then(exif_orientation_value)
            .or(network_orientation),
    );
    let searchable = searchable_exif(exif.as_ref());
    Ok(PhotoMetadata {
        searchable,
        taken_at,
        camera,
        aperture,
        lens,
        shutter_speed,
        iso,
        focal_length,
        exposure_bias,
        width: width.map(i64::from),
        height: height.map(i64::from),
        size_bytes: Some(attributes.size()),
        mtime,
        clip_ms: None,
    })
}

/// A video's date, length and size as displayed.
fn clip_metadata(path: &str, size: i64, mtime: Option<i64>) -> Result<PhotoMetadata> {
    use crate::clip::{details, picture, reader};
    anyhow::ensure!(size != 0, "source file is empty (0 bytes)");
    let id = crate::image_format::for_path(path).map(|format| format.id);
    let details = if matches!(id, Some("mp4" | "mov" | "3gp")) {
        let index = details::read_mp4(&mut *reader::open_for_details(path)?);
        // Downloaded videos of another type are often named .mp4. After an
        // input error there is nothing to learn from opening it again.
        index.or_else(|error| match error.is::<std::io::Error>() {
            true => Err(error),
            false => picture::inspect(path).map_err(|_| error),
        })?
    } else {
        picture::inspect(path)?
    };
    Ok(PhotoMetadata {
        searchable: db::metadata::SearchMetadata {
            has_exif: Some(false),
            ..Default::default()
        },
        taken_at: details::taken_at(&details, &crate::source::filename(path), mtime),
        width: Some(i64::from(details.width)),
        height: Some(i64::from(details.height)),
        size_bytes: Some(size),
        mtime,
        clip_ms: Some(details.length_ms.max(0)),
        ..Default::default()
    })
}

/// A bounded header fetch keeps direct SMB/NFS scans from copying originals.
/// EXIF in JPEG and many RAW containers lives near the start of the file.
fn network_exif(
    path: &str,
) -> Result<Option<(Option<u32>, Option<u32>, Option<exif::Exif>, Option<u16>)>> {
    #[cfg(target_os = "linux")]
    {
        if !crate::network_shares::private(path) {
            return Ok(None);
        }
        if crate::image_format::uses(path, crate::image_format::DecoderKind::Svg) {
            return Ok(None);
        }
        let bytes = crate::network_shares::read_range(path, 0, 512 * 1024)?;
        Ok(Some(network_metadata(path, &bytes, |offset, length| {
            crate::network_shares::read_range(path, offset, length)
        })?))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Ok(None)
    }
}

fn network_metadata(
    path: &str,
    bytes: &[u8],
    read_range: impl FnMut(u64, usize) -> Result<Vec<u8>>,
) -> Result<(Option<u32>, Option<u32>, Option<exif::Exif>, Option<u16>)> {
    let (mut width, mut height, exif) = network_header_metadata(bytes);
    let mut orientation = None;
    if crate::image_format::uses(path, crate::image_format::DecoderKind::Raw)
        && (width.unwrap_or_default() == 0 || height.unwrap_or_default() == 0)
    {
        // Returning Some from network_exif bypasses the local RAW decoder.
        // Resolve RAW geometry here without materializing the original.
        if let Some(geometry) = network_raw::dimensions(bytes, read_range) {
            width = width.filter(|v| *v > 0).or(Some(geometry.width));
            height = height.filter(|v| *v > 0).or(Some(geometry.height));
            orientation = geometry.orientation;
        }
    }
    Ok((width, height, exif, orientation))
}

// Shared by the bounded network fetch and header-only regression fixtures.
fn network_header_metadata(bytes: &[u8]) -> (Option<u32>, Option<u32>, Option<exif::Exif>) {
    let exif = exif_from_bytes(bytes);
    let width = exif
        .as_ref()
        .and_then(|data| exif_u32(data, Tag::PixelXDimension));
    let height = exif
        .as_ref()
        .and_then(|data| exif_u32(data, Tag::PixelYDimension));
    let dimensions = if width.unwrap_or_default() == 0 || height.unwrap_or_default() == 0 {
        jpeg_sof_dimensions(bytes)
    } else {
        None
    };
    // SOF axes describe stored pixels. read_metadata applies EXIF orientation
    // once, just as it does for locally obtained dimensions.
    let (width, height) = if let Some((sof_width, sof_height)) = dimensions {
        (
            width.filter(|value| *value > 0).or(Some(sof_width)),
            height.filter(|value| *value > 0).or(Some(sof_height)),
        )
    } else {
        (width, height)
    };
    (width, height, exif)
}

/// Read geometry without decoding pixels or reading beyond the supplied header.
/// Non-JPEG containers and a SOF outside the bounded fetch remain unsupported.
fn jpeg_sof_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut offset = 2;
    loop {
        if *bytes.get(offset)? != 0xff {
            return None;
        }
        while *bytes.get(offset)? == 0xff {
            offset += 1;
        }
        let marker = *bytes.get(offset)?;
        offset += 1;
        match marker {
            // Never search entropy-coded scan data for a marker.
            0x00 | 0xd8 | 0xd9 | 0xda => return None,
            0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let length = u16::from_be_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]) as usize;
        if length < 2 {
            return None;
        }
        let segment = bytes.get(offset + 2..offset.checked_add(length)?)?;
        // All JPEG SOF markers, excluding DHT (C4), JPG (C8), and DAC (CC).
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let height = u16::from_be_bytes([*segment.get(1)?, *segment.get(2)?]);
            let width = u16::from_be_bytes([*segment.get(3)?, *segment.get(4)?]);
            let components = *segment.get(5)? as usize;
            if components == 0 || segment.len() != 6 + 3 * components || width == 0 || height == 0 {
                return None;
            }
            return Some((u32::from(width), u32::from(height)));
        }
        offset += length;
    }
}

fn exif_from_bytes(bytes: &[u8]) -> Option<exif::Exif> {
    read_exif(&mut Cursor::new(bytes))
}

/// Keep every field the reader could parse. Lightroom Classic exports, for
/// one, carry a stray next-IFD pointer that the strict reader rejects
/// together with the date, camera and orientation.
///
/// The EXIF library loads a TIFF file whole, which most RAW files are, sensor
/// data included. Their fields normally sit at the start, so that is read
/// first.
pub(crate) fn read_exif<R: std::io::BufRead + std::io::Seek>(reader: &mut R) -> Option<exif::Exif> {
    let start = reader.stream_position().ok()?;
    if let Some(exif) = tiff_head_exif(reader) {
        return Some(exif);
    }
    reader.seek(std::io::SeekFrom::Start(start)).ok()?;
    match ExifReader::new()
        .continue_on_error(true)
        .read_from_container(reader)
    {
        Ok(exif) => Some(exif),
        // A partial result with no fields (e.g. a root IFD beyond a bounded
        // network header) is no EXIF at all.
        Err(exif::Error::PartialResult(partial)) => {
            let exif = partial.into_inner().0;
            let has_fields = exif.fields().len() > 0;
            has_fields.then_some(exif)
        }
        Err(_) => None,
    }
}

/// How much of a TIFF file is read before all of it.
const TIFF_HEAD: u64 = 1024 * 1024;

/// The fields of a TIFF file whose directories and values all lie in its
/// first part. The strict reader refuses anything that points beyond it, so
/// a result is the same as one from the whole file; `None` proves nothing.
fn tiff_head_exif(reader: &mut impl std::io::Read) -> Option<exif::Exif> {
    use std::io::Read;
    let mut head = vec![0; 4];
    reader.read_exact(&mut head).ok()?;
    if !matches!(&head[..], b"II\x2a\0" | b"MM\0\x2a") {
        return None;
    }
    reader.take(TIFF_HEAD - 4).read_to_end(&mut head).ok()?;
    ExifReader::new().read_raw(head).ok()
}

/// A JPEG whose Exif IFD carries a stray next-IFD pointer, as Lightroom
/// Classic exports can; the strict EXIF reader drops every field of it.
#[cfg(test)]
pub(crate) fn stray_next_ifd_jpeg() -> Vec<u8> {
    let mut tiff = vec![
        b'I', b'I', 0x2a, 0, 8, 0, 0, 0, // little-endian TIFF header
        1, 0, // IFD0: one entry
        0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, // Exif IFD at 26
        0, 0, 0, 0, // no next IFD
        1, 0, // Exif IFD: one entry
        0x03, 0x90, 2, 0, 20, 0, 0, 0, 44, 0, 0, 0, // DateTimeOriginal at 44
        8, 0, 0, 0, // stray next IFD pointer
    ];
    tiff.extend_from_slice(b"2026:12:12 06:24:17\0");
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&payload);
    jpeg.extend_from_slice(&[0xff, 0xd9]);
    jpeg
}

fn exif_aperture(exif: &exif::Exif) -> Option<f64> {
    // RAW cameras often store FNumber outside the primary IFD. Search all
    // parsed fields, then fall back to the equivalent APEX aperture value.
    let rational = |tag| {
        exif.fields()
            .find(|field| field.tag == tag)
            .and_then(|field| match &field.value {
                Value::Rational(values) => values.first().and_then(|value| {
                    (value.denom != 0).then_some(value.num as f64 / value.denom as f64)
                }),
                _ => None,
            })
    };
    rational(Tag::FNumber)
        .or_else(|| rational(Tag::ApertureValue).map(|value| 2_f64.powf(value / 2.0)))
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn exif_rational(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    exif.fields()
        .find(|field| field.tag == tag)
        .and_then(|field| rational_value(&field.value))
}

fn rational_value(value: &Value) -> Option<f64> {
    match value {
        Value::Rational(values) => values
            .first()
            .and_then(|value| (value.denom != 0).then_some(value.num as f64 / value.denom as f64)),
        Value::SRational(values) => values
            .first()
            .and_then(|value| (value.denom != 0).then_some(value.num as f64 / value.denom as f64)),
        _ => None,
    }
    .filter(|value| value.is_finite())
}

fn exif_text(exif: &exif::Exif, tag: Tag) -> Option<String> {
    exif.fields()
        .find(|field| field.tag == tag)
        .and_then(field_text)
}

fn exif_iso(exif: &exif::Exif) -> Option<i64> {
    // PhotographicSensitivity is the EXIF tag historically named ISOSpeedRatings.
    // Prefer the 32-bit ISO speed: older 16-bit sensitivity values may be
    // saturated, while either tag may be malformed in some camera files.
    [Tag::ISOSpeed, Tag::PhotographicSensitivity]
        .into_iter()
        .find_map(|tag| {
            exif.fields()
                .find(|field| field.tag == tag)
                .and_then(|field| iso_value(&field.value))
        })
}

fn iso_value(value: &Value) -> Option<i64> {
    match value {
        Value::Short(values) => values.first().map(|value| i64::from(*value)),
        Value::Long(values) => values.first().map(|value| i64::from(*value)),
        _ => None,
    }
    .filter(|value| *value > 0)
}

fn exif_orientation_value(exif: &exif::Exif) -> Option<u16> {
    exif.fields()
        .find(|field| field.tag == Tag::Orientation)
        .and_then(|field| match &field.value {
            Value::Short(values) => values.first().copied(),
            Value::Long(values) => values.first().copied().map(|value| value as u16),
            _ => None,
        })
        .filter(|orientation| (1..=8).contains(orientation))
}

fn exif_date(exif: &exif::Exif) -> Option<String> {
    exif.get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .and_then(field_text)
        .or_else(|| {
            exif.get_field(Tag::DateTime, In::PRIMARY)
                .and_then(field_text)
        })
        .map(|date| date.replace(':', "-").replacen('-', "-", 2))
}

fn field_text(field: &exif::Field) -> Option<String> {
    match &field.value {
        Value::Ascii(values) => values
            .first()
            .map(|value| {
                String::from_utf8_lossy(value)
                    .trim_matches(|character: char| character == '\0' || character.is_whitespace())
                    .to_string()
            })
            .filter(|value| !value.is_empty()),
        _ => Some(field.display_value().to_string()),
    }
}

fn exif_u32(exif: &exif::Exif, tag: Tag) -> Option<u32> {
    exif.get_field(tag, In::PRIMARY)
        .and_then(|field| match &field.value {
            Value::Long(values) => values.first().copied(),
            Value::Short(values) => values.first().copied().map(u32::from),
            _ => None,
        })
}

fn display_oriented_dimensions(
    width: Option<u32>,
    height: Option<u32>,
    orientation: Option<u16>,
) -> (Option<u32>, Option<u32>) {
    if orientation.is_some_and(|value| matches!(value, 5..=8)) {
        (height, width)
    } else {
        (width, height)
    }
}

/// Shared by local, RAW and bounded remote-header extraction.
fn searchable_exif(exif: Option<&exif::Exif>) -> db::metadata::SearchMetadata {
    let Some(data) = exif else {
        return db::metadata::SearchMetadata {
            has_exif: Some(false),
            gps: Some(false),
            ..Default::default()
        };
    };
    db::metadata::SearchMetadata {
        camera_make: exif_text(data, Tag::Make),
        camera_model: exif_text(data, Tag::Model),
        lens_make: exif_text(data, Tag::LensMake),
        lens_model: exif_text(data, Tag::LensModel),
        captured_at: exif_date(data),
        flash: exif_u32(data, Tag::Flash).map(|value| value & 1 != 0),
        white_balance: exif_u32(data, Tag::WhiteBalance).map(|value| match value {
            0 => "Auto".into(),
            1 => "Manual".into(),
            other => format!("EXIF {other}"),
        }),
        gps: Some(
            data.get_field(Tag::GPSLatitude, In::PRIMARY).is_some()
                && data.get_field(Tag::GPSLongitude, In::PRIMARY).is_some(),
        ),
        has_exif: Some(true),
    }
}

#[cfg(test)]
pub(crate) mod network_dimensions_regression_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_parses_from_a_bounded_jpeg_header() {
        let tiff = [
            b'I', b'I', 0x2a, 0, 8, 0, 0, 0, // little-endian TIFF header
            1, 0, // one IFD entry
            0x0f, 0x01, 2, 0, 6, 0, 0, 0, 26, 0, 0, 0, // Make = ASCII at offset 26
            0, 0, 0, 0, // no next IFD
            b'C', b'a', b'n', b'o', b'n', 0,
        ];
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(&tiff);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xff, 0xd9]);

        let parsed = exif_from_bytes(&jpeg).expect("EXIF should be readable without image pixels");
        assert_eq!(exif_text(&parsed, Tag::Make).as_deref(), Some("Canon"));
    }

    /// A TIFF with a camera name at `text_at`, then `size` bytes in all.
    fn tiff_with_make(text_at: u32, size: usize) -> Vec<u8> {
        let mut tiff = b"II\x2a\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x06\0\0\0".to_vec();
        tiff.extend(text_at.to_le_bytes());
        tiff.extend([0; 4]);
        tiff.resize(size, 0);
        tiff[text_at as usize..][..6].copy_from_slice(b"NIKON\0");
        tiff
    }

    #[test]
    fn a_raw_files_sensor_data_is_read_only_when_its_fields_lie_beyond_the_start() {
        let size = 4 * TIFF_HEAD as usize;
        for (text_at, whole) in [(64, false), (3 * TIFF_HEAD as u32, true)] {
            let mut file = Cursor::new(tiff_with_make(text_at, size));
            let exif = read_exif(&mut file).unwrap();
            assert_eq!(exif_text(&exif, Tag::Make).as_deref(), Some("NIKON"));
            assert_eq!(file.position() == size as u64, whole, "make at {text_at}");
        }
    }

    /// `PIC_TEST_RAW_FOLDERS`: folders of RAW files, separated by `:`.
    #[test]
    #[ignore = "needs PIC_TEST_RAW_FOLDERS"]
    fn real_raw_files_give_the_same_metadata_as_reading_them_whole() {
        let fields = |exif: Option<exif::Exif>| {
            exif.map(|exif| {
                exif.fields()
                    .map(|field| format!("{} {:?} {:?}", field.ifd_num, field.tag, field.value))
                    .collect::<Vec<_>>()
            })
        };
        let (mut files, mut from_head) = (0, 0);
        for folder in std::env::var("PIC_TEST_RAW_FOLDERS").unwrap().split(':') {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.to_str().unwrap();
                if !crate::image_format::uses(name, crate::image_format::DecoderKind::Raw) {
                    continue;
                }
                let open = || BufReader::new(fs::File::open(&path).unwrap());
                let whole = match ExifReader::new()
                    .continue_on_error(true)
                    .read_from_container(&mut open())
                {
                    Ok(exif) => Some(exif),
                    Err(exif::Error::PartialResult(partial)) => {
                        Some(partial.into_inner().0).filter(|exif| exif.fields().len() > 0)
                    }
                    Err(_) => None,
                };
                assert_eq!(fields(read_exif(&mut open())), fields(whole), "{name}");
                files += 1;
                if tiff_head_exif(&mut open()).is_some() {
                    from_head += 1;
                } else {
                    eprintln!("read whole: {name}");
                }
                eprintln!("{name} {:?}", crate::thumbnail::dimensions(name, &[]).ok());
            }
        }
        eprintln!("{files} files, {from_head} from their start");
        assert!(files > 0);
    }

    #[test]
    fn exif_date_survives_a_stray_next_ifd_pointer() {
        let jpeg = stray_next_ifd_jpeg();
        let parsed = exif_from_bytes(&jpeg).expect("partial EXIF should still be read");
        assert_eq!(exif_date(&parsed).as_deref(), Some("2026-12-12 06-24-17"));
    }

    #[test]
    fn exif_numeric_values_handle_unsigned_signed_and_missing() {
        assert_eq!(
            rational_value(&Value::Rational(vec![exif::Rational {
                num: 1,
                denom: 1000
            }])),
            Some(0.001)
        );
        assert_eq!(
            rational_value(&Value::SRational(vec![exif::SRational {
                num: -2,
                denom: 3
            }])),
            Some(-2.0 / 3.0)
        );
        assert_eq!(
            rational_value(&Value::Rational(vec![exif::Rational { num: 1, denom: 0 }])),
            None
        );
        assert_eq!(iso_value(&Value::Short(vec![3200])), Some(3200));
        assert_eq!(iso_value(&Value::Long(vec![12800])), Some(12800));
        assert_eq!(iso_value(&Value::Short(vec![0])), None);
    }

    #[test]
    fn configured_raw_fixture_exposes_aperture_and_orientation() {
        let Ok(path) = std::env::var("PICASA_TEST_RAW_METADATA") else {
            return;
        };
        let file = fs::File::open(path).unwrap();
        let exif = ExifReader::new()
            .read_from_container(&mut BufReader::new(file))
            .unwrap();
        assert!(exif_aperture(&exif).is_some_and(|value| value > 0.0));
        assert!(exif_orientation_value(&exif).is_some());
    }
}

#[cfg(test)]
mod photo_wall_orientation_tests {
    #[test]
    #[ignore = "requires a rotated RAW fixture in PICASA_TEST_RAW_METADATA"]
    fn configured_rotated_raw_fixture_has_display_oriented_wall_ratio() {
        use gio::prelude::*;
        let path = std::env::var("PICASA_TEST_RAW_METADATA")
            .expect("set PICASA_TEST_RAW_METADATA to an EXIF-rotated RAW photo");
        let exif = exif::Reader::new()
            .read_from_container(&mut std::io::BufReader::new(
                std::fs::File::open(&path).unwrap(),
            ))
            .unwrap();
        let orientation = super::exif_orientation_value(&exif).unwrap();
        assert!(
            (5..=8).contains(&orientation),
            "fixture must swap display axes"
        );
        let sensor = crate::thumbnail::dimensions(&path, &[]).unwrap();
        let attributes = gio::File::for_path(&path)
            .query_info(
                "time::modified,standard::size",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .unwrap();
        let metadata = super::read_metadata(&path, &attributes).unwrap();
        let display = (metadata.width.unwrap(), metadata.height.unwrap());
        assert_eq!(display, (i64::from(sensor.1), i64::from(sensor.0)));
        let photo = glib::Object::builder::<crate::photo_object::PhotoObject>()
            .property("width", display.0)
            .property("height", display.1)
            .build();
        let expected = display.0 as f64 / display.1 as f64;
        assert!((photo.photo_wall_aspect_ratio() - expected).abs() < 1e-9);
        photo.set_rotation(90);
        assert!((photo.photo_wall_aspect_ratio() - 1.0 / expected).abs() < 1e-9);
        eprintln!("RAW Wall fixture: orientation={orientation} sensor={sensor:?} display={display:?} ratio={expected:.6}");
    }

    #[test]
    fn catalog_dimensions_apply_exif_axes_before_pic_rotation() {
        for orientation in 1..=8 {
            let expected = if orientation >= 5 {
                (Some(4000), Some(6000))
            } else {
                (Some(6000), Some(4000))
            };
            assert_eq!(
                super::display_oriented_dimensions(Some(6000), Some(4000), Some(orientation)),
                expected
            );
        }
        assert_eq!(
            super::display_oriented_dimensions(None, None, None),
            (None, None)
        );
    }
}

#[cfg(test)]
mod metadata_filter_extraction_tests {
    use super::*;
    use gio::prelude::*;

    #[test]
    fn metadata_filter_raw_and_jpeg_share_exif_extraction() {
        let fields = vec![
            exif::Field {
                tag: Tag::Make,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKON CORPORATION".to_vec()]),
            },
            exif::Field {
                tag: Tag::Model,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKON Z 5".to_vec()]),
            },
            exif::Field {
                tag: Tag::LensMake,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"Nikon".to_vec()]),
            },
            exif::Field {
                tag: Tag::LensModel,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKKOR Z 24-70mm f/4 S".to_vec()]),
            },
            exif::Field {
                tag: Tag::PhotographicSensitivity,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![800]),
            },
            exif::Field {
                tag: Tag::PixelXDimension,
                ifd_num: In::PRIMARY,
                value: Value::Long(vec![6000]),
            },
            exif::Field {
                tag: Tag::PixelYDimension,
                ifd_num: In::PRIMARY,
                value: Value::Long(vec![4000]),
            },
            exif::Field {
                tag: Tag::Flash,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![1]),
            },
            exif::Field {
                tag: Tag::WhiteBalance,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![1]),
            },
            exif::Field {
                tag: Tag::DateTimeOriginal,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"2025:06:12 13:14:15".to_vec()]),
            },
        ];
        let root = std::env::temp_dir().join(format!("pic-filter-exif-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for little in [false, true] {
            let mut writer = exif::experimental::Writer::new();
            for field in &fields {
                writer.push_field(field);
            }
            let mut bytes = std::io::Cursor::new(Vec::new());
            writer.write(&mut bytes, little).unwrap();
            let tiff = bytes.into_inner();
            let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
            jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
            jpeg.extend(b"Exif\0\0");
            jpeg.extend(&tiff);
            jpeg.extend([0xff, 0xd9]);
            for (name, bytes) in [("sample.NEF", tiff), ("sample.jpg", jpeg)] {
                let path = root.join(name);
                std::fs::write(&path, bytes).unwrap();
                let info = gio::File::for_path(&path)
                    .query_info(
                        "time::modified,standard::size",
                        gio::FileQueryInfoFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .unwrap();
                let metadata = read_metadata(path.to_str().unwrap(), &info).unwrap();
                assert_eq!(metadata.iso, Some(800));
                assert_eq!(
                    metadata.searchable.camera_model.as_deref(),
                    Some("NIKON Z 5")
                );
                assert_eq!(metadata.searchable.lens_make.as_deref(), Some("Nikon"));
                assert_eq!(metadata.searchable.flash, Some(true));
                assert_eq!(metadata.searchable.white_balance.as_deref(), Some("Manual"));
                assert_eq!(metadata.searchable.gps, Some(false));
                assert_eq!(metadata.searchable.has_exif, Some(true));
                assert!(metadata
                    .searchable
                    .captured_at
                    .unwrap()
                    .starts_with("2025-06-12"));
            }
        }
        let empty = searchable_exif(None);
        assert_eq!(empty.has_exif, Some(false));
        assert!(empty.camera_model.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
