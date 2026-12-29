//! Photos (y2r-qnwh.16): the headers read here, the picture decoded small in `native/photo.c`.
//! For a confined process only (`reborn_library::photo_helper`): the files are nobody's word.
//! Of a photo's camera data only its turn and its small preview are read.
use crate::{loader::symbol, native::handle};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    ops::Range,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::OnceLock,
};

/// The largest file read.
const MAX_FILE: u64 = 40 << 20;
/// The largest pictures: 50 megapixels from a phone, 24 progressive (the decoder keeps those
/// whole), and 12 as PNG or WebP (decoded whole).
const MAX_JPEG: u64 = 52_000_000;
const MAX_PROGRESSIVE: u64 = 25_000_000;
const MAX_OTHER: u64 = 12_600_000;
/// Enough of a file for the camera's small preview.
const START: u64 = 256 << 10;
/// The smallest edge of a preview that is used.
const MIN_PREVIEW: u32 = 90;
const MAX_PREVIEW: usize = 64 << 10;
/// Zero bytes FFmpeg wants behind its input.
const PADDING: usize = 64;
const WHOLE: u32 = 1 << 16;

/// What a photo is decoded for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoSize {
    /// All of it, not larger than this.
    Within(u16, u16),
    /// A square of its middle.
    Square(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Why there is no picture. Never with a name or a path: this may be logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PhotoError {
    TooLarge = 1,
    Heic,
    NotAPhoto,
    Damaged,
    /// The file cannot be opened or read: often a card that is gone.
    Unreadable,
    /// It took too long.
    Slow,
    /// Nobody wants it any more.
    Stopped,
    /// The player's own fault: no process to decode in.
    NoReader,
}
impl PhotoError {
    pub fn from_code(code: u8) -> Option<Self> {
        [
            Self::TooLarge,
            Self::Heic,
            Self::NotAPhoto,
            Self::Damaged,
            Self::Unreadable,
            Self::Slow,
            Self::Stopped,
            Self::NoReader,
        ]
        .into_iter()
        .find(|e| *e as u8 == code)
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::TooLarge | Self::Slow => "This photo is too large to show.",
            Self::Heic => "HEIC photos can't be shown. Export them as JPEG.",
            Self::NotAPhoto => "This kind of picture can't be shown.",
            Self::Damaged => "This photo is damaged.",
            Self::Unreadable => "This photo can't be read.",
            Self::Stopped | Self::NoReader => "Photos can't be shown right now.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Png,
    Webp,
}
#[derive(Debug, PartialEq, Eq)]
struct Header {
    kind: Kind,
    width: u32,
    height: u32,
    progressive: bool,
    /// How the camera was held, 1 to 8 as in Exif.
    turn: u8,
    preview: Option<Range<usize>>,
}

/// Opens and decodes one photo.
pub fn read_photo(path: &Path, size: PhotoSize) -> Result<Photo, PhotoError> {
    let mut file = OpenOptions::new()
        .read(true)
        // A pipe with a photo's name must not hold the reader up.
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| PhotoError::Unreadable)?;
    let info = file.metadata().map_err(|_| PhotoError::Unreadable)?;
    if !info.is_file() {
        return Err(PhotoError::NotAPhoto);
    }
    let mut bytes = Vec::new();
    if let PhotoSize::Square(side) = size {
        more(&mut file, &mut bytes, START.min(info.len()))?;
        if let Some(photo) = from_preview(&bytes, side) {
            return Ok(photo);
        }
    }
    if info.len() > MAX_FILE {
        // Not `TooLarge` for a film or a HEIC.
        more(&mut file, &mut bytes, 64)?;
        kind(&bytes)?;
        return Err(PhotoError::TooLarge);
    }
    let left = info.len().saturating_sub(bytes.len() as u64);
    more(&mut file, &mut bytes, left)?;
    let header = header(&bytes)?;
    let pixels = u64::from(header.width) * u64::from(header.height);
    if pixels > most(&header) {
        return Err(PhotoError::TooLarge);
    }
    decode(&mut bytes, &header, (header.width, header.height), size)
}

fn more(file: &mut File, bytes: &mut Vec<u8>, length: u64) -> Result<(), PhotoError> {
    let room = usize::try_from(length).map_err(|_| PhotoError::TooLarge)? + PADDING;
    bytes
        .try_reserve_exact(room)
        .map_err(|_| PhotoError::TooLarge)?;
    match file.take(length).read_to_end(bytes) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::OutOfMemory => Err(PhotoError::TooLarge),
        Err(_) => Err(PhotoError::Unreadable),
    }
}

fn most(header: &Header) -> u64 {
    match header.kind {
        Kind::Jpeg if header.progressive => MAX_PROGRESSIVE,
        Kind::Jpeg => MAX_JPEG,
        _ => MAX_OTHER,
    }
}

/// The camera's own small picture, where it is large enough. A 3:2 photo's is often 4:3 with
/// black bars: only what has the photo's shape is taken.
fn from_preview(start: &[u8], side: u16) -> Option<Photo> {
    let photo = header(start).ok()?;
    let mut bytes = start.get(photo.preview.clone()?)?.to_vec();
    let own = header(&bytes).ok().filter(|h| h.kind == Kind::Jpeg)?;
    let [w, h, tw, th] = [photo.width, photo.height, own.width, own.height].map(u64::from);
    let (cw, ch) = if tw * h > th * w {
        (th * w / h, th)
    } else {
        (tw, tw * h / w)
    };
    let (cw, ch) = (cw as u32, ch as u32);
    if cw.min(ch) < MIN_PREVIEW || tw * th > 1 << 20 {
        return None;
    }
    let own = Header {
        turn: photo.turn,
        ..own
    };
    decode(&mut bytes, &own, (cw, ch), PhotoSize::Square(side)).ok()
}

type Decode = unsafe extern "C" fn(
    *mut u8,
    libc::c_int,
    libc::c_int,
    libc::c_int,
    i64,
    u32,
    u32,
    *mut u8,
    libc::c_int,
    libc::c_int,
) -> libc::c_int;
fn api() -> Result<Decode, PhotoError> {
    static API: OnceLock<Option<Decode>> = OnceLock::new();
    // SAFETY: the membrane stays loaded, and the type is rb_photo's in native/photo.c.
    API.get_or_init(|| unsafe { symbol(handle().ok()?, b"rb_photo\0").ok() })
        .ok_or(PhotoError::NoReader)
}
/// Whether photos can be decoded here; loads FFmpeg.
pub fn photos_ready() -> bool {
    api().is_ok()
}

/// `shape`: the middle of the picture that counts, at most its size.
fn decode(
    bytes: &mut Vec<u8>,
    header: &Header,
    shape: (u32, u32),
    size: PhotoSize,
) -> Result<Photo, PhotoError> {
    let decode = api()?;
    let turned = header.turn >= 5;
    let ((w, h), (part_w, part_h)) = match size {
        PhotoSize::Within(w, h) => {
            let room = if turned { (h, w) } else { (w, h) };
            (within(shape, room), shape)
        }
        PhotoSize::Square(side) => {
            let edge = shape.0.min(shape.1);
            ((u32::from(side), u32::from(side)), (edge, edge))
        }
    };
    if w == 0 || h == 0 {
        return Err(PhotoError::NotAPhoto);
    }
    // FFmpeg halves a JPEG up to three times while it decodes: the memory of the small one.
    let lowres = match header.kind {
        Kind::Jpeg => (1..=3)
            .take_while(|l| part_w >> l >= w && part_h >> l >= h)
            .count(),
        _ => 0,
    };
    let part = |part: u32, all: u32| {
        (u64::from(part) * u64::from(WHOLE) / u64::from(all.max(1))).clamp(1, WHOLE.into()) as u32
    };
    let length = i32::try_from(bytes.len()).map_err(|_| PhotoError::TooLarge)?;
    let mut rgba = Vec::new();
    let room = w as usize * h as usize * 4;
    if rgba.try_reserve_exact(room).is_err() || bytes.try_reserve_exact(PADDING).is_err() {
        return Err(PhotoError::TooLarge);
    }
    rgba.resize(room, 0);
    bytes.resize(bytes.len() + PADDING, 0);
    // FFmpeg counts lines and widths rounded up to its blocks.
    let most = (most(header) + (1 << 20)) as i64;
    // SAFETY: `length` bytes and their padding, and w * h * 4 bytes to write, live for the call.
    let result = unsafe {
        decode(
            bytes.as_mut_ptr(),
            length,
            header.kind as i32,
            lowres as i32,
            most,
            part(part_w, header.width),
            part(part_h, header.height),
            rgba.as_mut_ptr(),
            w as i32,
            h as i32,
        )
    };
    bytes.truncate(length as usize);
    match result {
        0 => Ok(turn(rgba, w, h, header.turn)),
        -1 => Err(PhotoError::TooLarge),
        _ => Err(PhotoError::Damaged),
    }
}

/// `shape` made to fit `room`, never larger than it is.
fn within((w, h): (u32, u32), room: (u16, u16)) -> (u32, u32) {
    let (most_w, most_h) = (u32::from(room.0), u32::from(room.1));
    if w <= most_w && h <= most_h {
        return (w, h);
    }
    let scaled = |a: u32, b: u32, c: u32| (u64::from(a) * u64::from(b) / u64::from(c)) as u32;
    if u64::from(w) * u64::from(most_h) > u64::from(h) * u64::from(most_w) {
        (most_w, scaled(h, most_w, w).max(1))
    } else {
        (scaled(w, most_h, h).max(1), most_h)
    }
}

/// The picture as it was seen, from how the camera was held.
fn turn(rgba: Vec<u8>, w: u32, h: u32, turn: u8) -> Photo {
    let (width, height) = if turn >= 5 { (h, w) } else { (w, h) };
    if !(2..=8).contains(&turn) {
        return Photo {
            width,
            height,
            rgba,
        };
    }
    let mut out = Vec::with_capacity(rgba.len());
    for y in 0..height {
        for x in 0..width {
            let (from_x, from_y) = match turn {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let at = (from_y as usize * w as usize + from_x as usize) * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    Photo {
        width,
        height,
        rgba: out,
    }
}

fn kind(b: &[u8]) -> Result<Kind, PhotoError> {
    const HEIC: [&[u8]; 8] = [
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1",
    ];
    if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Ok(Kind::Jpeg)
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(Kind::Png)
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Ok(Kind::Webp)
    } else if b.get(4..8) == Some(b"ftyp") && b.get(8..12).is_some_and(|k| HEIC.contains(&k)) {
        Err(PhotoError::Heic)
    } else if b.is_empty() {
        Err(PhotoError::Damaged)
    } else {
        Err(PhotoError::NotAPhoto)
    }
}
fn header(b: &[u8]) -> Result<Header, PhotoError> {
    let header = match kind(b)? {
        Kind::Jpeg => jpeg(b),
        Kind::Png => png(b),
        Kind::Webp => webp(b),
    };
    header
        .filter(|h| h.width > 0 && h.height > 0)
        .ok_or(PhotoError::Damaged)
}

fn number<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}
fn be16(b: &[u8], at: usize) -> Option<u32> {
    number(b, at).map(u16::from_be_bytes).map(u32::from)
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    number(b, at).map(u32::from_be_bytes)
}
fn le16(b: &[u8], at: usize) -> Option<u32> {
    number(b, at).map(u16::from_le_bytes).map(u32::from)
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    number(b, at).map(u32::from_le_bytes)
}

/// The segments up to the picture's size; the camera data stands before it.
fn jpeg(b: &[u8]) -> Option<Header> {
    let (mut at, mut camera) = (2, None);
    loop {
        if *b.get(at)? != 0xff {
            return None;
        }
        let marker = *b.get(at + 1)?;
        match marker {
            0xff => at += 1,
            0x01 | 0xd0..=0xd7 => at += 2,
            0xd8..=0xda => return None,
            _ => {
                let start = at + 4;
                let length = be16(b, at + 2)?.checked_sub(2)? as usize;
                // C4, C8 and CC are tables between the frame markers.
                if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                    let (turn, preview) = camera.unwrap_or((1, None));
                    return Some(Header {
                        kind: Kind::Jpeg,
                        height: be16(b, start + 1)?,
                        width: be16(b, start + 3)?,
                        progressive: !matches!(marker, 0xc0 | 0xc1),
                        turn,
                        preview,
                    });
                }
                if marker == 0xe1 && camera.is_none() {
                    let body = b.get(start..start + length)?;
                    if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                        let (turn, preview) = exif(tiff);
                        let base = start + 6;
                        camera = Some((turn, preview.map(|p| p.start + base..p.end + base)));
                    }
                }
                at = start + length;
            }
        }
    }
}
fn png(b: &[u8]) -> Option<Header> {
    if b.get(12..16)? != b"IHDR" {
        return None;
    }
    let (mut at, mut turn) = (8, 1);
    // The camera data stands before the picture's.
    while let (Some(length), Some(name)) = (be32(b, at), b.get(at + 4..at + 8)) {
        if name == b"IDAT" {
            break;
        }
        let end = (at + 8).checked_add(length as usize)?;
        if name == b"eXIf" {
            turn = b.get(at + 8..end).map_or(1, |tiff| exif(tiff).0);
            break;
        }
        at = end.checked_add(4)?;
    }
    Some(Header {
        kind: Kind::Png,
        width: be32(b, 16)?,
        height: be32(b, 20)?,
        progressive: false,
        turn,
        preview: None,
    })
}
fn webp(b: &[u8]) -> Option<Header> {
    let mut turn = 1;
    let (width, height) = match b.get(12..16)? {
        b"VP8X" => {
            let edge = |at| Some((le32(b, at)? & 0xff_ffff) + 1);
            let mut at = 12;
            while let (Some(name), Some(length)) = (b.get(at..at + 4), le32(b, at + 4)) {
                let end = (at + 8).checked_add(length as usize)?;
                if name == b"EXIF" {
                    let tiff = b.get(at + 8..end).unwrap_or_default();
                    turn = exif(tiff.strip_prefix(b"Exif\0\0").unwrap_or(tiff)).0;
                    break;
                }
                at = end.checked_add(end & 1)?;
            }
            (edge(24)?, (le32(b, 26)? >> 8) + 1)
        }
        b"VP8L" => {
            let bits = le32(b, 21)?;
            ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
        }
        b"VP8 " => (le16(b, 26)? & 0x3fff, le16(b, 28)? & 0x3fff),
        _ => return None,
    };
    Some(Header {
        kind: Kind::Webp,
        width,
        height,
        progressive: false,
        turn,
        preview: None,
    })
}

/// The turn and the place of the preview. Two directories are read, each once: a chain of them
/// that points back at itself is not followed.
fn exif(tiff: &[u8]) -> (u8, Option<Range<usize>>) {
    let read = || {
        let big = match tiff.get(..4)? {
            b"MM\0*" => true,
            b"II*\0" => false,
            _ => return None,
        };
        let short = |at| if big { be16(tiff, at) } else { le16(tiff, at) };
        let long = |at| if big { be32(tiff, at) } else { le32(tiff, at) };
        // The place of an entry's value, and where the next directory stands.
        let entry = |directory: usize, wanted: u32| {
            (0..short(directory)? as usize)
                .map_while(|i| directory.checked_add(2 + i * 12))
                .take_while(|at| at.checked_add(12).is_some_and(|end| end <= tiff.len()))
                .find(|at| short(*at) == Some(wanted))
                .map(|at| at + 8)
        };
        let first = long(4)? as usize;
        let turn = entry(first, 0x0112)
            .and_then(short)
            .filter(|t| (1..=8).contains(t));
        let preview = || {
            let next = first.checked_add(2 + short(first)? as usize * 12)?;
            let second = long(next).filter(|at| *at != 0)? as usize;
            let start = long(entry(second, 0x0201)?)? as usize;
            let length = long(entry(second, 0x0202)?)? as usize;
            let range = start..start.checked_add(length)?;
            let fits = length <= MAX_PREVIEW && tiff.get(range.clone())?.starts_with(&[0xff, 0xd8]);
            fits.then_some(range)
        };
        Some((turn.unwrap_or(1) as u8, preview()))
    };
    read().unwrap_or((1, None))
}

#[cfg(test)]
#[path = "photo_tests.rs"]
mod tests;
