//! A song's rating as its tags give it, 0 to 100 (20 a star). Taggers agree on no one scale:
//! ID3 has POPM (1 to 255, uneven), FMPS_RATING and `RATING:who` are 0.0 to 1.0, a plain RATING
//! is 1 to 5 stars or up to 100. None: no rating, 0, or nothing that can be read as one.
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

/// Which of the tags a text came from (`rating_scale` in media.c).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scale {
    Plain,
    Fraction,
    /// FFmpeg names MP4's "explicit" mark (0, 1, 2, 4) "rating" too: no small number counts.
    Mp4,
}
pub(crate) fn from_text(text: &str, scale: Scale) -> Option<u8> {
    let value: f64 = text.trim().replace(',', ".").parse().ok()?;
    let of_100 = match scale {
        Scale::Fraction if value <= 1. => value * 100.,
        Scale::Plain if value <= 5. => value * 20.,
        Scale::Plain | Scale::Mp4 if (10. ..=100.).contains(&value) => value,
        _ => return None,
    };
    (of_100 >= 1.).then_some(of_100.round() as u8)
}

/// Stars as players write them to POPM: 1, 64, 128, 196, 255 (Windows, foobar2000, Mp3tag),
/// MediaMonkey's halves between them; anything else falls to the nearest whole star's range.
fn from_popm(byte: u8) -> Option<u8> {
    Some(match byte {
        0 => return None,
        13 => 10,
        54 => 30,
        118 => 50,
        186 => 70,
        242 => 90,
        1..=31 => 20,
        32..=95 => 40,
        96..=159 => 60,
        160..=223 => 80,
        224.. => 100,
    })
}

const MOST_FRAMES: usize = 512;
/// A POPM frame is an address and a few numbers.
const MOST_POPM: u64 = 1024;

/// The rating in the ID3v2 tag an MP3 begins with, which FFmpeg leaves out: the first POPM frame
/// that rates the song (each player may have its own).
pub fn id3_rating(path: &Path) -> Option<u8> {
    read(BufReader::new(File::open(path).ok()?))
}
fn read(mut file: impl Read) -> Option<u8> {
    let mut head = [0u8; 10];
    file.read_exact(&mut head).ok()?;
    let (version, flags) = (head[3], head[5]);
    if &head[..3] != b"ID3" || !(2..=4).contains(&version) {
        return None;
    }
    let tag = file.take(u64::from(synchsafe(&head[6..10])?));
    // Before 2.4 the whole tag is written so, frame sizes counting the bytes as they were.
    if flags & 0x80 != 0 && version < 4 {
        let tag = Unsynchronised {
            from: tag,
            ff: false,
        };
        frames(tag, version, flags)
    } else {
        frames(tag, version, flags)
    }
}
fn frames(mut tag: impl Read, version: u8, flags: u8) -> Option<u8> {
    if flags & 0x40 != 0 && version > 2 {
        let mut size = [0u8; 4];
        tag.read_exact(&mut size).ok()?;
        // 2.4 counts these four bytes too.
        let rest = if version == 4 {
            synchsafe(&size)?.checked_sub(4)?
        } else {
            u32::from_be_bytes(size)
        };
        skip(&mut tag, u64::from(rest))?;
    }
    for _ in 0..MOST_FRAMES {
        let mut head = [0u8; 10];
        let head = &mut head[..if version == 2 { 6 } else { 10 }];
        tag.read_exact(head).ok()?;
        if head[0] == 0 {
            return None; // padding
        }
        let (size, popm) = if version == 2 {
            let size = u32::from_be_bytes([0, head[3], head[4], head[5]]);
            (size, &head[..3] == b"POP")
        } else {
            let plain = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
            // Some writers of 2.4 kept 2.3's plain sizes.
            let size = match version {
                4 => synchsafe(&head[4..8]).unwrap_or(plain),
                _ => plain,
            };
            (size, &head[..4] == b"POPM")
        };
        let size = u64::from(size);
        if !popm || size > MOST_POPM {
            skip(&mut tag, size)?;
            continue;
        }
        let mut body = vec![0; size as usize];
        tag.read_exact(&mut body).ok()?;
        // 2.4 may put the frame's length before it.
        let from = if version == 4 && head[9] & 1 != 0 {
            4
        } else {
            0
        };
        let mut rest = body.iter().skip(from).skip_while(|&&b| b != 0).skip(1);
        if let Some(rating) = rest.next().and_then(|&r| from_popm(r)) {
            return Some(rating);
        }
    }
    None
}
fn synchsafe(b: &[u8]) -> Option<u32> {
    b.iter()
        .all(|b| b & 0x80 == 0)
        .then(|| b.iter().fold(0, |n, &b| n << 7 | u32::from(b)))
}
fn skip(from: &mut impl Read, bytes: u64) -> Option<()> {
    let passed = std::io::copy(&mut from.by_ref().take(bytes), &mut std::io::sink()).ok()?;
    (passed == bytes).then_some(())
}
/// Drops the 0 that unsynchronisation put behind each FF.
struct Unsynchronised<R> {
    from: R,
    ff: bool,
}
impl<R: Read> Read for Unsynchronised<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.from.read(out)?;
            let mut kept = 0;
            for i in 0..n {
                let byte = out[i];
                if !(self.ff && byte == 0) {
                    out[kept] = byte;
                    kept += 1;
                }
                self.ff = byte == 0xFF;
            }
            if kept > 0 || n == 0 {
                return Ok(kept);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(version: u8, id: &str, body: &[u8]) -> Vec<u8> {
        let n = body.len() as u32;
        let mut out = id.as_bytes().to_vec();
        match version {
            2 => out.extend(&n.to_be_bytes()[1..]),
            3 => out.extend(n.to_be_bytes()),
            _ => out.extend(safe(n)),
        }
        if version > 2 {
            out.extend([0, 0]);
        }
        out.extend(body);
        out
    }
    fn safe(n: u32) -> [u8; 4] {
        [n >> 21, n >> 14, n >> 7, n].map(|b| b as u8 & 0x7F)
    }
    fn tag(version: u8, flags: u8, frames: &[Vec<u8>]) -> Vec<u8> {
        let mut body = frames.concat();
        body.extend([0; 32]);
        let mut out = vec![b'I', b'D', b'3', version, 0, flags];
        out.extend(safe(body.len() as u32));
        out.extend(body);
        out.extend([0xFF, 0xFB, 0x90, 0x64]);
        out
    }
    fn popm(who: &str, rating: u8) -> Vec<u8> {
        [who.as_bytes(), &[0, rating, 0, 0, 0, 7]].concat()
    }

    #[test]
    fn popm_is_read_in_each_id3_version_behind_a_large_picture() {
        let picture = vec![0x80; 300_000];
        for (version, title, image, id) in [
            (2, "TT2", "PIC", "POP"),
            (3, "TIT2", "APIC", "POPM"),
            (4, "TIT2", "APIC", "POPM"),
        ] {
            let who = "Windows Media Player 9 Series";
            let frames = [
                frame(version, title, b"\0Song"),
                frame(version, image, &picture),
                frame(version, id, &popm(who, 196)),
            ];
            assert_eq!(read(&tag(version, 0, &frames)[..]), Some(80), "2.{version}");
        }
    }

    #[test]
    fn the_first_frame_that_rates_counts() {
        let rated = |who, r| frame(3, "POPM", &popm(who, r));
        let song = tag(
            3,
            0,
            &[
                rated("no@email", 0),
                rated("MusicBee", 128),
                rated("b", 255),
            ],
        );
        assert_eq!(read(&song[..]), Some(60));
        assert_eq!(read(&tag(3, 0, &[rated("no@email", 0)])[..]), None);
    }

    #[test]
    fn unsynchronised_and_extended_tags_are_read() {
        // As stored: a 0 behind every FF, the size of the frame as before.
        let rated = |version, r| frame(version, "POPM", &popm("a", r));
        let plain = [frame(3, "APIC", &[0xFF; 9]), rated(3, 255)].concat();
        let mut stored = vec![];
        for b in plain {
            stored.push(b);
            if b == 0xFF {
                stored.push(0);
            }
        }
        assert_eq!(read(&tag(3, 0x80, &[stored])[..]), Some(100));
        let extended = [vec![0, 0, 0, 6, 0, 0, 0, 0, 0, 0], rated(3, 64)];
        assert_eq!(read(&tag(3, 0x40, &extended)[..]), Some(40));
        let extended = [vec![0, 0, 0, 6, 1, 0], rated(4, 64)];
        assert_eq!(read(&tag(4, 0x40, &extended)[..]), Some(40));
    }

    #[test]
    fn a_damaged_tag_is_no_rating_and_never_a_failure() {
        let title = frame(3, "TIT2", b"\0Song");
        let good = tag(3, 0, &[title, frame(3, "POPM", &popm("a", 255))]);
        for end in 0..good.len() {
            let _ = read(&good[..end]);
        }
        for at in 0..good.len() - 4 {
            for byte in [0, 0x7F, 0x80, 0xFF] {
                let mut bad = good.clone();
                bad[at] = byte;
                let _ = read(&bad[..]);
            }
        }
        for body in [&b"no end"[..], b""] {
            assert_eq!(read(&tag(3, 0, &[frame(3, "POPM", body)])[..]), None);
        }
        assert_eq!(read(&b"RIFF"[..]), None);
    }

    #[test]
    fn stars_of_every_scale_agree() {
        let stars = |bytes: [u8; 5]| bytes.map(|b| from_popm(b).unwrap());
        assert_eq!(stars([1, 64, 128, 196, 255]), [20, 40, 60, 80, 100]);
        assert_eq!(stars([13, 54, 118, 186, 242]), [10, 30, 50, 70, 90]);
        for (text, scale, want) in [
            ("5", Scale::Plain, Some(100)),
            ("3", Scale::Plain, Some(60)),
            ("3.5", Scale::Plain, Some(70)),
            ("80", Scale::Plain, Some(80)),
            ("100", Scale::Plain, Some(100)),
            ("0", Scale::Plain, None),
            ("7", Scale::Plain, None),
            ("101", Scale::Plain, None),
            ("-1", Scale::Plain, None),
            ("NaN", Scale::Plain, None),
            ("inf", Scale::Plain, None),
            ("good", Scale::Plain, None),
            ("", Scale::Plain, None),
            ("0.8", Scale::Fraction, Some(80)),
            ("0,8", Scale::Fraction, Some(80)),
            ("1", Scale::Fraction, Some(100)),
            ("0.0", Scale::Fraction, None),
            ("4", Scale::Fraction, None),
            // MP4's "explicit" and "clean" marks are no stars.
            ("1", Scale::Mp4, None),
            ("4", Scale::Mp4, None),
            ("60", Scale::Mp4, Some(60)),
        ] {
            assert_eq!(from_text(text, scale), want, "{text} {scale:?}");
        }
    }
}
