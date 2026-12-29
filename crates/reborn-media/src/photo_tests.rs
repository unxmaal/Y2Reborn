use super::*;
use std::{fs, path::PathBuf};

fn fixture(name: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    base.join("../../assets/fixtures/photos").join(name)
}
fn bytes(name: &str) -> Vec<u8> {
    fs::read(fixture(name)).unwrap()
}
/// Decodes `bytes` as a file of its own.
fn show(bytes: &[u8], size: PhotoSize) -> Result<Photo, PhotoError> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("reborn-photo-{}-{n}", std::process::id());
    let path = std::env::temp_dir().join(name);
    fs::write(&path, bytes).unwrap();
    let photo = read_photo(&path, size);
    fs::remove_file(path).unwrap();
    photo
}
/// The nearest plain colour at a place of the picture, in hundredths of its edges.
fn colour(photo: &Photo, x: u32, y: u32) -> char {
    let at = (photo.height * y / 100 * photo.width + photo.width * x / 100) as usize * 4;
    let [r, g, b] = [0, 1, 2].map(|i| i32::from(photo.rgba[at + i]));
    let far = |(_, c): &(char, [i32; 3])| (r - c[0]).abs() + (g - c[1]).abs() + (b - c[2]).abs();
    [
        ('r', [220, 20, 20]),
        ('g', [20, 200, 20]),
        ('b', [20, 20, 220]),
        ('y', [230, 230, 20]),
        ('-', [128, 128, 128]),
        ('k', [0, 0, 0]),
    ]
    .into_iter()
    .min_by_key(far)
    .unwrap()
    .0
}
fn corners(photo: &Photo) -> String {
    [(20, 20), (80, 20), (20, 80), (80, 80)]
        .map(|(x, y)| colour(photo, x, y))
        .iter()
        .collect()
}
const SCREEN: PhotoSize = PhotoSize::Within(480, 360);
/// Where the turn stands in camera.jpg: SOI, the segment's head, "Exif", the TIFF head, a count.
fn turned(turn: u8) -> Vec<u8> {
    let mut b = bytes("camera.jpg");
    let exif = b.windows(6).position(|w| w == b"Exif\0\0").unwrap() + 6;
    assert_eq!(b[exif + 10..exif + 12], [0x12, 1]);
    b[exif + 18] = turn;
    b
}

#[test]
fn photos_fit_the_screen_and_are_never_made_larger() {
    for (name, w, h) in [
        ("camera.jpg", 480, 320),
        ("progressive.jpg", 480, 360),
        ("square.png", 320, 240),
        ("plain.webp", 320, 240),
        ("large-progressive.jpg", 432, 360),
    ] {
        let photo = read_photo(&fixture(name), SCREEN).unwrap();
        assert_eq!((photo.width, photo.height), (w, h), "{name}");
        assert_eq!(photo.rgba.len(), (w * h * 4) as usize);
        if !name.starts_with("large") {
            assert_eq!(corners(&photo), "rgby", "{name}");
        }
    }
}

#[test]
fn a_photo_stands_as_the_camera_was_held() {
    for (turn, seen) in [
        (1, "rgby"),
        (2, "gryb"),
        (3, "ybgr"),
        (4, "byrg"),
        (5, "rbgy"),
        (6, "bryg"),
        (7, "ygbr"),
        (8, "gyrb"),
        // Not a turn: as it is.
        (0, "rgby"),
        (9, "rgby"),
    ] {
        let photo = show(&turned(turn), SCREEN).unwrap();
        let size = if (5..9).contains(&turn) {
            (240, 360)
        } else {
            (480, 320)
        };
        assert_eq!((photo.width, photo.height), size, "{turn}");
        assert_eq!(corners(&photo), seen, "{turn}");
    }
    // The same data in a WebP, where it stands behind the picture, and in a PNG.
    let photo = read_photo(&fixture("alpha.webp"), SCREEN).unwrap();
    assert_eq!((photo.width, photo.height), (240, 320));
    assert_eq!(corners(&photo), "bryg");
    let mut png = bytes("square.png");
    let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x03\0\0\0\0\0\0";
    let mut chunk = (tiff.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"eXIf");
    chunk.extend_from_slice(tiff);
    chunk.extend_from_slice(&[0; 4]);
    png.splice(33..33, chunk);
    assert_eq!(corners(&show(&png, SCREEN).unwrap()), "ybgr");
}

#[test]
fn a_small_picture_comes_from_the_cameras_own_without_its_black_bars() {
    let small = show(&turned(1), PhotoSize::Square(128)).unwrap();
    assert_eq!((small.width, small.height), (128, 128));
    for (x, y) in [(2, 2), (97, 2), (2, 97), (97, 97), (50, 50)] {
        assert_eq!(colour(&small, x, y), '-', "{x} {y}");
    }
    // Only the start of the file was read for it.
    let mut cut = turned(1);
    cut.truncate(5000);
    assert!(show(&cut, PhotoSize::Square(128)).is_ok_and(|p| p == small));
    // Without one the photo itself is made small, its middle square.
    let small = read_photo(&fixture("progressive.jpg"), PhotoSize::Square(128)).unwrap();
    assert_eq!((small.width, small.height), (128, 128));
    assert_eq!(corners(&small), "rgby");
    // One that is no picture does not hide the photo.
    let mut broken = turned(1);
    let jpeg = broken.windows(2).skip(2).position(|w| w == [0xff, 0xd8]);
    let preview = jpeg.unwrap() + 2;
    broken[preview + 2..preview + 400].fill(0);
    let small = show(&broken, PhotoSize::Square(128)).unwrap();
    assert_eq!(corners(&small), "rgby");
}

#[test]
fn what_cannot_be_shown_says_why() {
    let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
    let [mut large, mut progressive, mut png] =
        ["camera.jpg", "progressive.jpg", "square.png"].map(bytes);
    let size_at =
        |b: &[u8], marker: u8| b.windows(2).rposition(|w| w == [0xff, marker]).unwrap() + 5;
    let at = size_at(&large, 0xc0);
    large[at..at + 4].copy_from_slice(&[0x40, 0, 0x40, 0]);
    let at = size_at(&progressive, 0xc2);
    // 6000 x 5000: fine for another JPEG, not for a progressive one.
    progressive[at..at + 4].copy_from_slice(&[0x13, 0x88, 0x17, 0x70]);
    png[16..24].copy_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x10, 0]);
    for (name, bytes, error) in [
        ("heic", &heic[..], PhotoError::Heic),
        ("text", b"holiday", PhotoError::NotAPhoto),
        ("empty", b"", PhotoError::Damaged),
        ("large", &large, PhotoError::TooLarge),
        ("progressive", &progressive, PhotoError::TooLarge),
        ("png", &png, PhotoError::TooLarge),
        ("no picture", b"\xff\xd8\xff\xd9", PhotoError::Damaged),
    ] {
        assert_eq!(show(bytes, SCREEN), Err(error), "{name}");
        // The camera's own small picture is there for a photo that is too large.
        let small = show(bytes, PhotoSize::Square(128));
        assert_eq!(small.err(), (name != "large").then_some(error), "{name}");
    }
    let folder = read_photo(&std::env::temp_dir(), SCREEN);
    assert_eq!(folder, Err(PhotoError::NotAPhoto));
    let gone = read_photo(Path::new("/nowhere/a.jpg"), SCREEN);
    assert_eq!(gone, Err(PhotoError::Unreadable));
    assert!(PhotoError::Heic.message().contains("Export them as JPEG"));
    for code in 1..=8 {
        assert_eq!(PhotoError::from_code(code).map(|e| e as u8), Some(code));
    }
    assert_eq!(
        (PhotoError::from_code(0), PhotoError::from_code(9)),
        (None, None)
    );
}

#[test]
fn a_file_longer_than_the_limit_is_refused_by_what_it_is() {
    let path = std::env::temp_dir().join(format!("reborn-photo-long-{}", std::process::id()));
    for (start, error) in [
        (&b"\xff\xd8\xff\xe0"[..], PhotoError::TooLarge),
        (b"\0\0\0\x18ftypheic", PhotoError::Heic),
        (b"\0\0\0\x18ftypqt  ", PhotoError::NotAPhoto),
    ] {
        fs::write(&path, start).unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(MAX_FILE + 1).unwrap();
        assert_eq!(read_photo(&path, SCREEN), Err(error));
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn a_photo_cut_short_is_shown_as_far_as_it_goes() {
    let mut cut = bytes("camera.jpg");
    cut.truncate(cut.len() - 1500);
    let photo = show(&cut, SCREEN).unwrap();
    assert_eq!(&corners(&photo)[..2], "rg");
}

/// Camera data that points outside, back at itself or claims more than there is.
#[test]
fn lying_camera_data_changes_nothing_but_the_turn() {
    let whole = turned(1);
    let exif_at = whole.windows(6).position(|w| w == b"Exif\0\0").unwrap() + 6;
    let photo = show(&whole, SCREEN).unwrap();
    // The two directories' places, their counts, and the preview's place and length.
    for at in [4, 8, 34, 38, 60, 72] {
        for value in [0u32, 1, 8, 38, 0x7fff_ffff, 0xffff_fff0, u32::MAX] {
            let mut lie = whole.clone();
            lie[exif_at + at..exif_at + at + 4].copy_from_slice(&value.to_le_bytes());
            let shown = show(&lie, SCREEN).unwrap();
            assert_eq!(shown.rgba.len(), photo.rgba.len(), "{at} {value}");
            show(&lie, PhotoSize::Square(128)).unwrap();
        }
    }
    // A second directory that is the first one again.
    let tiff = &whole[exif_at..];
    let mut round = tiff[..200].to_vec();
    round[34..38].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(exif(&round), (1, None));
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
    /// A few bytes changed, cut out, doubled or lost at the end; mostly near the headers.
    fn spoil(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut b = bytes.to_vec();
        for _ in 0..=self.roll(6) {
            let near = if self.roll(3) > 0 { 700 } else { b.len() };
            let at = self.roll(near.min(b.len()).max(1));
            match self.roll(6) {
                0 => b.truncate(at),
                1 => drop(b.splice(at..at, [0xff; 3])),
                2 => drop(b.drain(at..(at + self.roll(40)).min(b.len()))),
                3 => b.iter_mut().skip(at).take(4).for_each(|b| *b = 0xff),
                4 => b.iter_mut().skip(at).take(4).for_each(|b| *b = 0),
                _ => {
                    let new = self.roll(256) as u8;
                    b.iter_mut().skip(at).take(1).for_each(|b| *b = new);
                }
            }
            if b.is_empty() {
                break;
            }
        }
        b
    }
}
const ALL: [&str; 5] = [
    "camera.jpg",
    "progressive.jpg",
    "square.png",
    "plain.webp",
    "alpha.webp",
];

#[test]
fn spoiled_headers_never_lead_outside_the_file() {
    let seeds = ALL.map(bytes);
    let mut dice = Dice(0x5eed);
    for n in 0..200_000 {
        let b = dice.spoil(&seeds[n % seeds.len()]);
        if let Ok(header) = header(&b) {
            assert!(header.width > 0 && header.height > 0 && (1..=8).contains(&header.turn));
            assert!(header.preview.is_none_or(|p| b.get(p).is_some()));
        }
    }
}

/// `REBORN_PHOTO_ROUNDS` sets how many; a crash of the decoder ends the test program.
#[test]
fn spoiled_photos_give_a_picture_or_an_error() {
    let rounds = std::env::var("REBORN_PHOTO_ROUNDS").ok();
    let rounds = rounds.and_then(|n| n.parse().ok()).unwrap_or(1500);
    let seeds = ALL.map(bytes);
    let mut dice = Dice(0xca3e7a);
    let mut shown = 0;
    for n in 0..rounds {
        let b = dice.spoil(&seeds[n % seeds.len()]);
        let size = if dice.roll(2) == 0 {
            SCREEN
        } else {
            PhotoSize::Square(128)
        };
        if let Ok(photo) = show(&b, size) {
            assert_eq!(photo.rgba.len(), (photo.width * photo.height * 4) as usize);
            assert!(photo.width <= 480 && photo.height <= 360);
            shown += 1;
        }
    }
    assert!(shown > rounds / 10 && shown < rounds, "{shown} of {rounds}");
}
