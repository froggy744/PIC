/// Nikon Z cameras commonly put a 160x120 RGB thumbnail directly in the root
/// TIFF IFD rather than in a JPEG thumbnail directory. Reading its single
/// strip avoids decoding any large preview or RAW sensor data.
fn nef_uncompressed_thumbnail(path: &std::path::Path) -> Result<Option<DecodedThumbnailSource>> {
    let mut file = fs::File::open(path)?;
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let little_endian = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(None),
    };
    if tiff_u16(&header[2..4], little_endian) != 42 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(u64::from(tiff_u32(
        &header[4..8],
        little_endian,
    ))))?;
    let count = read_tiff_u16(&mut file, little_endian)? as usize;
    if count > 1024 {
        return Ok(None);
    }
    let (mut width, mut height, mut compression, mut samples, mut offset, mut length) =
        (None, None, None, None, None, None);
    for _ in 0..count {
        let mut entry = [0; 12];
        file.read_exact(&mut entry)?;
        let tag = tiff_u16(&entry[..2], little_endian);
        let field_type = tiff_u16(&entry[2..4], little_endian);
        let item_count = tiff_u32(&entry[4..8], little_endian);
        if item_count != 1 {
            continue;
        }
        let value = match field_type {
            3 => u32::from(tiff_u16(&entry[8..10], little_endian)),
            4 => tiff_u32(&entry[8..12], little_endian),
            _ => continue,
        };
        match tag {
            0x0100 => width = Some(value),
            0x0101 => height = Some(value),
            0x0103 => compression = Some(value),
            0x0111 => offset = Some(value),
            0x0115 => samples = Some(value),
            0x0117 => length = Some(value),
            _ => {}
        }
    }
    let (Some(width), Some(height), Some(1), Some(3), Some(offset), Some(length)) =
        (width, height, compression, samples, offset, length)
    else {
        return Ok(None);
    };
    let expected = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(3));
    if width == 0
        || height == 0
        || expected != Some(length)
        || u64::from(offset) + u64::from(length) > file.metadata()?.len()
    {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut pixels = vec![0; length as usize];
    file.read_exact(&mut pixels)?;
    let image = image::RgbImage::from_raw(width, height, pixels)
        .context("invalid NEF embedded RGB thumbnail")?;
    Ok(Some(DecodedThumbnailSource {
        image,
        source_width: width,
        source_height: height,
        scale: "embedded TIFF thumbnail",
    }))
}

fn nef_embedded_thumbnail(path: &std::path::Path) -> Result<Option<Vec<u8>>> {
    read_nef_jpeg(path, false)
}

/// The smallest camera JPEG that still fills a `max_edge` thumbnail: a NEF
/// holds several, and unpacking the full-size one takes ten times as long.
/// It must show the same picture in the same colours as the full-size one,
/// so a different shape or a missing colour profile rules it out.
fn nef_thumbnail_jpeg(path: &std::path::Path, max_edge: u32) -> Result<Option<Vec<u8>>> {
    let mut file = fs::File::open(path)?;
    let file_size = file.metadata()?.len();
    nef_thumbnail_jpeg_from(&mut file, file_size, max_edge)
}

fn nef_thumbnail_jpeg_from(
    file: &mut (impl Read + Seek),
    file_size: u64,
    max_edge: u32,
) -> Result<Option<Vec<u8>>> {
    let mut streams = Vec::new();
    for (offset, length, _, _) in nef_jpeg_streams(file, file_size, true)? {
        if u64::from(offset) + u64::from(length) > file_size {
            continue;
        }
        if let Some(header) = nef_jpeg_header_at(file, offset, length)? {
            streams.push((offset, length, header));
        }
    }
    let area = |header: &NefJpegHeader| u64::from(header.width) * u64::from(header.height);
    let Some(&(_, _, full)) = streams.iter().max_by_key(|(_, _, header)| area(header)) else {
        return Ok(None);
    };
    let shape = |header: &NefJpegHeader| f64::from(header.width) / f64::from(header.height);
    let chosen = streams
        .iter()
        .filter(|(_, length, header)| {
            *length <= 100 * 1024 * 1024
                && header.width.max(header.height) >= max_edge
                && (shape(header) / shape(&full) - 1.0).abs() < 0.02
                && (header.icc || !full.icc)
        })
        .min_by_key(|(_, _, header)| area(header));
    let Some(&(offset, length, _)) = chosen else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

fn nef_embedded_preview(path: &std::path::Path) -> Result<Option<Vec<u8>>> {
    read_nef_jpeg(path, true)
}

fn read_nef_jpeg(path: &std::path::Path, largest: bool) -> Result<Option<Vec<u8>>> {
    let mut file = fs::File::open(path)?;
    let file_size = file.metadata()?.len();
    read_nef_jpeg_from_reader(&mut file, file_size, largest)
}

/// Width and height of the largest embedded camera JPEG, from its header
/// alone (the stream's first 128 KiB; the whole stream only when its header
/// runs longer). The viewer's Scene2 size rule asks this on every Fit, so
/// it must not read the preview twice (gate A3).
fn nef_embedded_preview_dimensions(path: &std::path::Path) -> Result<Option<(u32, u32)>> {
    const HEADER_BYTES: usize = 128 * 1024;
    let mut file = fs::File::open(path)?;
    let file_size = file.metadata()?.len();
    let Some((offset, length)) = nef_jpeg_stream(&mut file, file_size, true)? else {
        return Ok(None);
    };
    if length == 0 || u64::from(offset) + u64::from(length) > file_size {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut head = vec![0; (length as usize).min(HEADER_BYTES)];
    file.read_exact(&mut head)?;
    if !head.starts_with(&[0xff, 0xd8]) {
        return Ok(None);
    }
    match jpeg_dimensions(&head) {
        Ok(dimensions) => Ok(Some(dimensions)),
        Err(_) if length as usize > head.len() => nef_embedded_preview(path)?
            .map(|bytes| jpeg_dimensions(&bytes))
            .transpose(),
        Err(error) => Err(error),
    }
}

fn nef_embedded_preview_from_bytes(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut cursor = Cursor::new(bytes);
    read_nef_jpeg_from_reader(&mut cursor, bytes.len() as u64, true)
}

fn read_nef_jpeg_from_reader(
    reader: &mut (impl Read + Seek),
    file_size: u64,
    largest: bool,
) -> Result<Option<Vec<u8>>> {
    let Some((offset, length)) = nef_jpeg_stream(reader, file_size, largest)? else {
        return Ok(None);
    };
    // A malformed tag must never request an unbounded allocation or seek.
    if length == 0
        || length > 100 * 1024 * 1024
        || u64::from(offset) + u64::from(length) > file_size
    {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut bytes = vec![0; length as usize];
    reader.read_exact(&mut bytes)?;
    Ok((bytes.starts_with(&[0xff, 0xd8])).then_some(bytes))
}
#[cfg(target_os = "linux")]
const REMOTE_NEF_METADATA_READ_AHEAD: usize = 4096;
#[cfg(target_os = "linux")]
struct RemoteNefReader<'a> {
    reference: &'a str,
    position: u64,
    size: u64,
    /// The start of the file, when it was asked for in one read.
    head: Vec<u8>,
    cache_offset: u64,
    cache: Vec<u8>,
    metadata_reads: usize,
    metadata_bytes: usize,
    metadata_started: std::time::Instant,
}
#[cfg(target_os = "linux")]
impl<'a> RemoteNefReader<'a> {
    fn open(reference: &'a str) -> Result<Self> {
        Ok(Self {
            reference,
            position: 0,
            size: crate::network_shares::stat(reference)?.size,
            head: Vec::new(),
            cache_offset: 0,
            cache: Vec::new(),
            metadata_reads: 0,
            metadata_bytes: 0,
            metadata_started: std::time::Instant::now(),
        })
    }
    /// With the first 256 KB, which hold a NEF's directories and its 640 px
    /// JPEG: one read in place of many small ones.
    fn open_with_head(reference: &'a str) -> Result<Self> {
        let mut reader = Self::open(reference)?;
        let length = reader.size.min(256 * 1024) as usize;
        reader.head = crate::source::read_range(reference, 0, length)?;
        Ok(reader)
    }
    fn cached(&self) -> bool {
        self.position >= self.cache_offset
            && self.position < self.cache_offset + self.cache.len() as u64
    }
    fn read_metadata_block(&mut self) -> std::io::Result<()> {
        let length = REMOTE_NEF_METADATA_READ_AHEAD.min((self.size - self.position) as usize);
        self.cache = crate::source::read_range(self.reference, self.position, length)
            .map_err(std::io::Error::other)?;
        self.cache_offset = self.position;
        self.metadata_reads += 1;
        self.metadata_bytes += self.cache.len();
        Ok(())
    }
}
#[cfg(target_os = "linux")]
impl std::io::Read for RemoteNefReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.position >= self.size || buffer.is_empty() {
            return Ok(0);
        }
        if let Some(rest) = self.head.get(self.position as usize..).filter(|rest| !rest.is_empty()) {
            let received = buffer.len().min(rest.len());
            buffer[..received].copy_from_slice(&rest[..received]);
            self.position += received as u64;
            return Ok(received);
        }
        if buffer.len() > REMOTE_NEF_METADATA_READ_AHEAD {
            let requested = buffer.len().min((self.size - self.position) as usize);
            let bytes = crate::source::read_range(self.reference, self.position, requested)
                .map_err(std::io::Error::other)?;
            let received = bytes.len();
            buffer[..received].copy_from_slice(&bytes);
            self.position += received as u64;
            return Ok(received);
        }
        if !self.cached() {
            self.read_metadata_block()?
        }
        let start = (self.position - self.cache_offset) as usize;
        let received = buffer.len().min(self.cache.len() - start);
        buffer[..received].copy_from_slice(&self.cache[start..start + received]);
        self.position += received as u64;
        Ok(received)
    }
}
#[cfg(target_os = "linux")]
impl std::io::Seek for RemoteNefReader<'_> {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let next = match from {
            SeekFrom::Start(v) => v as i128,
            SeekFrom::Current(v) => self.position as i128 + v as i128,
            SeekFrom::End(v) => self.size as i128 + v as i128,
        };
        if next < 0 || next > self.size as i128 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "NEF seek outside file",
            ));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}
#[cfg(target_os = "linux")]
fn remote_nef_embedded_jpeg(reference: &str, largest: bool) -> Result<Option<Vec<u8>>> {
    let mut file = RemoteNefReader::open(reference)?;
    let file_size = file.size;
    let Some((offset, length)) = nef_jpeg_stream(&mut file, file_size, largest)? else {
        return Ok(None);
    };
    if length == 0
        || length > 100 * 1024 * 1024
        || u64::from(offset) + u64::from(length) > file.size
    {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut bytes = vec![0; length as usize];
    let preview_started = std::time::Instant::now();
    file.read_exact(&mut bytes)?;
    crate::network_shares::trace("REMOTE_RAW",format!("operation={} extension=nef metadata_reads={} metadata_bytes={} metadata_ms={} preview_offset={offset} preview_length={length} preview_ms={}",if largest{"lightbox"}else{"thumbnail"},file.metadata_reads,file.metadata_bytes,file.metadata_started.elapsed().as_millis(),preview_started.elapsed().as_millis()));
    Ok((bytes.starts_with(&[0xff, 0xd8])).then_some(bytes))
}

/// What a network NEF's thumbnail is made from, and its orientation.
#[cfg(target_os = "linux")]
fn remote_nef_thumbnail(
    reference: &str,
    max_edge: u32,
) -> Result<Option<(DecodedThumbnailSource, u16)>> {
    let mut file = RemoteNefReader::open_with_head(reference)?;
    let size = file.size;
    let Some(bytes) = nef_thumbnail_jpeg_from(&mut file, size, max_edge)? else {
        return Ok(None);
    };
    let decoded = decode_nef_jpeg_thumbnail(&bytes, max_edge, reference)?;
    Ok(Some((decoded, tiff_root_orientation(&mut file).unwrap_or(1))))
}

/// Whether a stored thumbnail came from a network NEF's 160×120 JPEG, as they
/// did until 2026-12-27: blurry, and 4:3 although the photo is not. `photo`
/// is the photo's own size, where known.
pub(crate) fn from_tiny_nef_jpeg(path: &str, stored: (u32, u32), photo: Option<(i64, i64)>) -> bool {
    let four_to_three = |long: f64, short: f64| short > 0.0 && (long / short * 0.75 - 1.0).abs() < 0.02;
    let (width, height) = stored;
    remote_nef(path)
        && width.max(height) * 3 == width.min(height) * 4
        && photo.is_none_or(|(width, height)| {
            width > 0 && height > 0 && !four_to_three(width.max(height) as f64, width.min(height) as f64)
        })
}

#[cfg(target_os = "linux")]
fn remote_nef_orientation(reference: &str) -> Option<u16> {
    let mut file = RemoteNefReader::open(reference).ok()?;
    tiff_root_orientation(&mut file)
}

// Only the root IFD is needed: do not scan or preload RAW sensor strips.
fn tiff_root_orientation(file: &mut (impl Read + Seek)) -> Option<u16> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0; 8];
    file.read_exact(&mut header).ok()?;
    let little = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    if tiff_u16(&header[2..4], little) != 42 {
        return None;
    }
    file.seek(SeekFrom::Start(u64::from(tiff_u32(&header[4..8], little))))
        .ok()?;
    let count = read_tiff_u16(file, little).ok()? as usize;
    if count > 1024 {
        return None;
    }
    for _ in 0..count {
        let mut entry = [0; 12];
        file.read_exact(&mut entry).ok()?;
        if tiff_u16(&entry[..2], little) == 0x0112 && tiff_u32(&entry[4..8], little) == 1 {
            let value = match tiff_u16(&entry[2..4], little) {
                3 => tiff_u16(&entry[8..10], little),
                4 => u16::try_from(tiff_u32(&entry[8..12], little)).ok()?,
                _ => return None,
            };
            return (1..=8).contains(&value).then_some(value);
        }
    }
    None
}

/// Offset, length, and the width and height its directory gives.
type NefJpegStream = (u32, u32, Option<u32>, Option<u32>);

/// Locate JPEGInterchangeFormat streams in classic TIFF IFDs, including the
/// Nikon SubIFDs that kamadak-exif deliberately does not expose as IFD1, and
/// with `maker_note` the 640 px preview in Nikon's own directory.
fn nef_jpeg_streams(
    file: &mut (impl Read + Seek),
    file_size: u64,
    maker_note: bool,
) -> Result<Vec<NefJpegStream>> {
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let little_endian = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(Vec::new()),
    };
    if tiff_u16(&header[2..4], little_endian) != 42 {
        return Ok(Vec::new());
    }
    let mut pending = vec![tiff_u32(&header[4..8], little_endian)];
    let mut visited = std::collections::HashSet::new();
    let mut candidates = Vec::new();
    let mut nikon_directory = None;

    while let Some(ifd_offset) = pending.pop() {
        if ifd_offset == 0 || !visited.insert(ifd_offset) || visited.len() > 256 {
            continue;
        }
        file.seek(SeekFrom::Start(u64::from(ifd_offset)))?;
        let count = read_tiff_u16(file, little_endian)? as usize;
        if count > 1024 {
            continue;
        }
        let (mut jpeg_offset, mut jpeg_length, mut jpeg_width, mut jpeg_height) =
            (None, None, None, None);
        for _ in 0..count {
            let mut entry = [0; 12];
            file.read_exact(&mut entry)?;
            let tag = tiff_u16(&entry[..2], little_endian);
            let field_type = tiff_u16(&entry[2..4], little_endian);
            let item_count = tiff_u32(&entry[4..8], little_endian);
            let value = tiff_u32(&entry[8..12], little_endian);
            let scalar = match (field_type, item_count) {
                (3, 1) => Some(u32::from(tiff_u16(&entry[8..10], little_endian))),
                (4, 1) => Some(value),
                _ => None,
            };
            match tag {
                0x0100 if scalar.is_some() => jpeg_width = scalar,
                0x0101 if scalar.is_some() => jpeg_height = scalar,
                0x0201 if item_count == 1 && matches!(field_type, 3 | 4) => {
                    jpeg_offset = Some(value)
                }
                0x0202 if item_count == 1 && matches!(field_type, 3 | 4) => {
                    jpeg_length = Some(value)
                }
                // SubIFDs may point to several preview/thumbnail directories.
                0x014a if field_type == 4 && item_count > 0 && item_count <= 64 => {
                    if item_count == 1 {
                        pending.push(value);
                    } else {
                        let return_position = file.stream_position()?;
                        file.seek(SeekFrom::Start(u64::from(value)))?;
                        for _ in 0..item_count {
                            pending.push(read_tiff_u32(file, little_endian)?);
                        }
                        file.seek(SeekFrom::Start(return_position))?;
                    }
                }
                0x927c if maker_note && item_count > 18 => nikon_directory = Some(value),
                // Nikon often stores a preview IFD through this private tag.
                0x8769 | 0x014a if field_type == 4 && item_count == 1 => pending.push(value),
                _ => {}
            }
        }
        if let (Some(offset), Some(length)) = (jpeg_offset, jpeg_length) {
            candidates.push((offset, length, jpeg_width, jpeg_height));
        }
        pending.push(read_tiff_u32(file, little_endian)?);
    }
    if let Some(offset) = nikon_directory {
        // Unreadable maker data only means one preview fewer.
        if let Ok(Some(stream)) = nikon_preview_stream(file, file_size, offset) {
            candidates.push(stream);
        }
    }
    candidates.retain(|(_, length, _, _)| *length > 0);
    Ok(candidates)
}

/// The preview in Nikon's maker note, a TIFF of its own: tag 0x0011 of its
/// first directory points to the directory of the preview.
fn nikon_preview_stream(
    file: &mut (impl Read + Seek),
    file_size: u64,
    offset: u32,
) -> Result<Option<NefJpegStream>> {
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut header = [0; 18];
    file.read_exact(&mut header)?;
    let little_endian = match &header[10..12] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(None),
    };
    if &header[..6] != b"Nikon\0" || tiff_u16(&header[12..14], little_endian) != 42 {
        return Ok(None);
    }
    let base = u64::from(offset) + 10;
    let mut values = |directory: u32, tags: [u16; 2]| -> Result<[Option<u32>; 2]> {
        file.seek(SeekFrom::Start(base + u64::from(directory)))?;
        let mut found = [None; 2];
        for _ in 0..read_tiff_u16(file, little_endian)?.min(1024) {
            let mut entry = [0; 12];
            file.read_exact(&mut entry)?;
            let tag = tiff_u16(&entry[..2], little_endian);
            if tiff_u16(&entry[2..4], little_endian) == 4
                && tiff_u32(&entry[4..8], little_endian) == 1
            {
                for (value, wanted) in found.iter_mut().zip(tags) {
                    if tag == wanted {
                        *value = Some(tiff_u32(&entry[8..12], little_endian));
                    }
                }
            }
        }
        Ok(found)
    };
    let [Some(preview), _] = values(tiff_u32(&header[14..18], little_endian), [0x0011, 0])? else {
        return Ok(None);
    };
    let [Some(start), Some(length)] = values(preview, [0x0201, 0x0202])? else {
        return Ok(None);
    };
    let start = base + u64::from(start);
    Ok((start + u64::from(length) <= file_size)
        .then(|| u32::try_from(start).ok())
        .flatten()
        .map(|start| (start, length, None, None)))
}

fn nef_jpeg_stream(
    file: &mut (impl Read + Seek),
    file_size: u64,
    largest: bool,
) -> Result<Option<(u32, u32)>> {
    let mut candidates = nef_jpeg_streams(file, file_size, false)?;
    // Nikon's JpgFromRaw stream often has no dimensions in its TIFF IFD. Read
    // only its JPEG header to find the actual pixel size; compressed byte size
    // can rank a lower-resolution OtherImage above the full-size camera frame.
    if largest {
        for (offset, length, width, height) in &mut candidates {
            if width.is_none() || height.is_none() {
                let end = u64::from(*offset).checked_add(u64::from(*length));
                if end.is_some_and(|end| end <= file_size) {
                    if let Some((jpeg_width, jpeg_height)) =
                        nef_jpeg_dimensions_at(file, *offset, *length)?
                    {
                        *width = Some(jpeg_width);
                        *height = Some(jpeg_height);
                    }
                }
            }
        }
    }

    // The thumbnail path keeps its existing byte-size choice for fast reads.
    // The Lightbox path instead selects by pixel area and uses byte length as
    // a tie-breaker or fallback when dimensions cannot be recovered.
    let candidates = candidates.into_iter();
    Ok(if largest {
        candidates
            .max_by_key(|(_, length, width, height)| {
                (
                    width
                        .zip(*height)
                        .map(|(width, height)| u64::from(width) * u64::from(height))
                        .unwrap_or(0),
                    *length,
                )
            })
            .map(|(offset, length, _, _)| (offset, length))
    } else {
        candidates
            .min_by_key(|(_, length, _, _)| *length)
            .map(|(offset, length, _, _)| (offset, length))
    })
}

fn nef_jpeg_dimensions_at(
    file: &mut (impl Read + Seek),
    offset: u32,
    length: u32,
) -> Result<Option<(u32, u32)>> {
    Ok(nef_jpeg_header_at(file, offset, length)?.map(|header| (header.width, header.height)))
}

/// What a JPEG's header says, read without its pixels.
#[derive(Clone, Copy)]
struct NefJpegHeader {
    width: u32,
    height: u32,
    /// It brings its own colour profile.
    icc: bool,
}

fn nef_jpeg_header_at(
    file: &mut (impl Read + Seek),
    offset: u32,
    length: u32,
) -> Result<Option<NefJpegHeader>> {
    let mut icc = false;
    if length < 2 {
        return Ok(None);
    }
    let end = u64::from(offset) + u64::from(length);
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut soi = [0; 2];
    file.read_exact(&mut soi)?;
    if soi != [0xff, 0xd8] {
        return Ok(None);
    }

    loop {
        if file.stream_position()? >= end {
            return Ok(None);
        }
        let mut byte = [0; 1];
        file.read_exact(&mut byte)?;
        if byte[0] != 0xff {
            continue;
        }
        loop {
            if file.stream_position()? >= end {
                return Ok(None);
            }
            file.read_exact(&mut byte)?;
            if byte[0] != 0xff {
                break;
            }
        }
        let marker = byte[0];
        if marker == 0xd9 || marker == 0xda {
            return Ok(None);
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }

        if file
            .stream_position()?
            .checked_add(2)
            .is_none_or(|next| next > end)
        {
            return Ok(None);
        }
        let mut segment_length = [0; 2];
        file.read_exact(&mut segment_length)?;
        let segment_length = u16::from_be_bytes(segment_length);
        if segment_length < 2 {
            return Ok(None);
        }
        let segment_end = file.stream_position()? + u64::from(segment_length - 2);
        if segment_end > end {
            return Ok(None);
        }
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if segment_length < 7 {
                return Ok(None);
            }
            let mut frame = [0; 5];
            file.read_exact(&mut frame)?;
            let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
            let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
            return Ok((width > 0 && height > 0).then_some(NefJpegHeader { width, height, icc }));
        }
        if marker == 0xe2 && segment_length >= 14 {
            let mut name = [0; 12];
            file.read_exact(&mut name)?;
            icc |= &name == b"ICC_PROFILE\0";
        }
        file.seek(SeekFrom::Start(segment_end))?;
    }
}

#[cfg(test)]
mod nef_jpeg_selection_tests {
    use super::*;

    fn append_ifd(bytes: &mut Vec<u8>, offset: u32, length: u32, next: u32) {
        bytes.extend(2u16.to_le_bytes());
        for (tag, value) in [(0x0201u16, offset), (0x0202u16, length)] {
            bytes.extend(tag.to_le_bytes());
            bytes.extend(4u16.to_le_bytes());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(next.to_le_bytes());
    }

    fn append_jpeg(bytes: &mut Vec<u8>, width: u16, height: u16, length: usize) {
        bytes.extend([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8]);
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.extend([1, 1, 0x11, 0, 0xff, 0xd9]);
        bytes.resize(bytes.len() + length - 17, 0);
    }

    #[test]
    fn black_hidden_in_the_last_blocks_of_a_camera_jpeg_stays_hidden() {
        // As a D300S writes it: 570×375 shown of 576×376 stored.
        let stored = image::RgbImage::from_fn(576, 376, |x, y| {
            image::Rgb(if x < 570 && y < 375 { [200; 3] } else { [0; 3] })
        });
        let pixels = TurboImage {
            pixels: stored.as_raw().as_slice(),
            width: 576,
            pitch: 576 * 3,
            height: 376,
            format: PixelFormat::RGB,
        };
        let mut jpeg = turbojpeg::compress(pixels, 95, turbojpeg::Subsamp::Sub2x1).unwrap().to_vec();
        let frame = jpeg.windows(2).position(|marker| marker == [0xff, 0xc0]).unwrap();
        jpeg[frame + 5..frame + 9].copy_from_slice(&[0x01, 0x77, 0x02, 0x3a]);
        let darkest = |image: &image::RgbImage| image.pixels().map(|pixel| pixel[1]).min().unwrap();
        let uneven = decode_jpeg_turbo_with_max(&jpeg, 320).unwrap().image;
        assert!(darkest(&uneven) < 100, "5/8 shows it: this is what must not happen");
        for max_edge in [100, 200, 320, 400, 570] {
            let image = decode_nef_jpeg_thumbnail(&jpeg, max_edge, "/d300s.nef").unwrap().image;
            assert!(image.width() >= max_edge);
            assert!(darkest(&image) > 180, "{max_edge}: a dark edge of {}", darkest(&image));
        }
    }

    #[test]
    fn an_embedded_jpeg_is_only_scaled_by_what_divides_it_evenly() {
        for (width, height, target, scale) in [
            (6048, 4032, 320, "1/8"),
            (640, 424, 320, "1/2"),
            (570, 375, 320, "1/1"),
            (1620, 1080, 320, "1/4"),
            (1620, 1080, 640, "1/2"),
            // Large and odd: a faint edge rather than a slow full decode.
            (6001, 4001, 320, "1/8"),
        ] {
            assert_eq!(embedded_scale_for(width, height, target).1, scale, "{width}x{height}");
        }
    }

    /// A NEF of these JPEGs: width, height, whether it has a colour profile.
    fn nef(jpegs: &[(u16, u16, bool)]) -> std::path::PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
        let first = 8 + jpegs.len() as u32 * 30;
        for index in 0..jpegs.len() as u32 {
            let next = if index + 1 < jpegs.len() as u32 { 8 + (index + 1) * 30 } else { 0 };
            append_ifd(&mut bytes, first + index * 100, 100, next);
        }
        for &(width, height, icc) in jpegs {
            let start = bytes.len();
            append_jpeg(&mut bytes, width, height, 100);
            if icc {
                let mut profile = vec![0xff, 0xe2, 0, 14];
                profile.extend(b"ICC_PROFILE\0");
                bytes.splice(start + 2..start + 2, profile);
                bytes.truncate(start + 100);
            }
        }
        let path = std::env::temp_dir().join(format!(
            "pic-nef-choice-{}-{}.nef",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_thumbnail_uses_the_smallest_jpeg_that_shows_the_same_picture() {
        let full = (6048, 4032, false);
        let small = (640, 424, false);
        for (jpegs, max_edge, chosen, why) in [
            (vec![(160, 120, false), full, (1620, 1080, false), small], 320, 640, "large enough"),
            (vec![full, (1620, 1080, false), small], 1024, 1620, "a larger thumbnail"),
            (vec![full, small], 1024, 6048, "nothing smaller is enough"),
            (vec![full, (640, 480, false)], 320, 6048, "another shape: black bars"),
            (vec![(6048, 4032, true), small], 320, 6048, "the small one lost the colour profile"),
            (vec![(6048, 4032, true), (640, 424, true)], 320, 640, "both have it"),
        ] {
            let path = nef(&jpegs);
            let bytes = nef_thumbnail_jpeg(&path, max_edge).unwrap().unwrap();
            let header = nef_jpeg_header_at(&mut Cursor::new(&bytes), 0, bytes.len() as u32);
            assert_eq!(header.unwrap().unwrap().width, chosen, "{why}");
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn only_a_network_nef_with_a_4_by_3_thumbnail_of_another_shape_is_blurry() {
        let nef = "nfs://nas/photos/a.NEF";
        let photo = Some((6048, 4032));
        for (path, stored, photo, blurry, why) in [
            (nef, (320, 240), photo, true, "from the 160x120 JPEG"),
            (nef, (240, 320), Some((4032, 6048)), true, "upright"),
            (nef, (160, 120), photo, true, "not enlarged"),
            (nef, (320, 212), photo, false, "from the 640x424 JPEG"),
            (nef, (320, 240), Some((4000, 3000)), false, "the photo is 4:3"),
            (nef, (320, 240), Some((0, 0)), false, "its size is not known yet"),
            (nef, (320, 240), None, true, "Make all thumbnails asks without a size"),
            ("/photos/a.NEF", (320, 240), photo, false, "a local file"),
            ("nfs://nas/photos/a.jpg", (320, 240), photo, false, "not a NEF"),
        ] {
            assert_eq!(from_tiny_nef_jpeg(path, stored, photo), blurry, "{why}");
        }
    }

    #[test]
    fn selects_nef_jpegs_by_pixel_area_not_compressed_bytes() {
        let first_ifd = 8u32;
        let second_ifd = first_ifd + 2 + 2 * 12 + 4;
        let first_jpeg = second_ifd + 2 + 2 * 12 + 4;
        let second_jpeg = first_jpeg + 100;
        let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
        append_ifd(&mut bytes, first_jpeg, 100, second_ifd);
        append_ifd(&mut bytes, second_jpeg, 20, 0);
        append_jpeg(&mut bytes, 640, 424, 100);
        append_jpeg(&mut bytes, 3936, 2624, 20);

        assert_eq!(
            nef_jpeg_stream(&mut Cursor::new(&bytes), bytes.len() as u64, true).unwrap(),
            Some((second_jpeg, 20)),
            "the full-size JPEG must win even when it compresses to fewer bytes"
        );
    }
}

fn read_tiff_u16(file: &mut impl Read, little_endian: bool) -> Result<u16> {
    let mut bytes = [0; 2];
    file.read_exact(&mut bytes)?;
    Ok(tiff_u16(&bytes, little_endian))
}

fn read_tiff_u32(file: &mut impl Read, little_endian: bool) -> Result<u32> {
    let mut bytes = [0; 4];
    file.read_exact(&mut bytes)?;
    Ok(tiff_u32(&bytes, little_endian))
}

fn tiff_u16(bytes: &[u8], little_endian: bool) -> u16 {
    if little_endian {
        u16::from_le_bytes([bytes[0], bytes[1]])
    } else {
        u16::from_be_bytes([bytes[0], bytes[1]])
    }
}

fn tiff_u32(bytes: &[u8], little_endian: bool) -> u32 {
    if little_endian {
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

#[cfg(test)]
mod tiff_orientation_io_tests {
    use super::*;
    struct MetadataOnly(std::io::Cursor<Vec<u8>>);
    impl Read for MetadataOnly {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            assert!(self.0.position() + bytes.len() as u64 <= 22, "orientation read sensor pixels");
            self.0.read(bytes)
        }
    }
    impl Seek for MetadataOnly {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(position)
        }
    }
    #[test]
    fn malformed_tiff_orientation_defaults_without_reading_sensor_data() {
        for value in [0u32, 9, 65537] {
            let mut bytes = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x04\0\x01\0\0\0".to_vec();
            bytes.extend(value.to_le_bytes());
            let mut file = MetadataOnly(std::io::Cursor::new(bytes));
            assert_eq!(orientation_from_container(&mut file), 1);
        }
        let mut file = std::io::Cursor::new(b"II\x2a\0\xff\xff\xff\xff".to_vec());
        assert_eq!(orientation_from_container(&mut file), 1);
    }

    #[test]
    fn tiff_orientation_reads_only_root_metadata_in_both_byte_orders() {
        for little in [true, false] {
            for kind in [3u16, 4] {
                for value in 1..=8u32 {
                    let u16_bytes = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
                    let u32_bytes = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
                    let mut bytes = if little { b"II".to_vec() } else { b"MM".to_vec() };
                    bytes.extend(u16_bytes(42));
                    bytes.extend(u32_bytes(8));
                    bytes.extend(u16_bytes(1));
                    bytes.extend(u16_bytes(0x112));
                    bytes.extend(u16_bytes(kind));
                    bytes.extend(u32_bytes(1));
                    if kind == 3 {
                        bytes.extend(u16_bytes(value as u16));
                        bytes.extend([0, 0]);
                    } else {
                        bytes.extend(u32_bytes(value));
                    }
                    let mut file = MetadataOnly(std::io::Cursor::new(bytes));
                    assert_eq!(orientation_from_container(&mut file), value as u16);
                }
            }
        }
    }
}

fn orientation_from_container(file: &mut (impl Read + Seek)) -> u16 {
    let mut header = [0; 8];
    if file.read_exact(&mut header).is_err() {
        return 1;
    }
    let classic_tiff = (&header[..2] == b"II" && header[2..4] == [42, 0])
        || (&header[..2] == b"MM" && header[2..4] == [0, 42]);
    if classic_tiff {
        // Missing/invalid orientation in a TIFF defaults to upright. Falling
        // back to the EXIF library here would read the entire RAW into RAM.
        return tiff_root_orientation(file).unwrap_or(1);
    }
    if file.seek(SeekFrom::Start(0)).is_err() {
        return 1;
    }
    crate::photo_metadata::read_exif(&mut BufReader::new(file))
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|field| field.value.get_uint(0))
                .and_then(|value| u16::try_from(value).ok())
                .filter(|orientation| (1..=8).contains(orientation))
        })
        .unwrap_or(1)
}
