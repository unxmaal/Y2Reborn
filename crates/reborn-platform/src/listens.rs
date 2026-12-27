//! The songs heard since the last sync, one JSON line each, for the program that syncs music.
use reborn_core::listen::{End, Heard};
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// About 20,000 songs; a computer that never comes back must not fill the storage.
const MAX_BYTES: u64 = 5 << 20;
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

/// 32 hex digits, or the computer refuses it: of the boot, the start and the queue entry.
fn line_id(boot: &str, started_ms: u64, entry: u64) -> String {
    let boot = boot.chars().filter(char::is_ascii_hexdigit).take(12);
    let boot = boot.collect::<String>().to_ascii_lowercase();
    let (started, entry) = (started_ms & 0xffff_ffff_ffff, entry & 0xffff_ffff);
    format!("{boot:0>12}{started:012x}{entry:08x}")
}

#[derive(Serialize)]
struct Line<'a> {
    id: String,
    path: &'a str,
    duration_ms: u64,
    left_at_ms: u64,
    end: &'static str,
    boot: &'a str,
    started_ms: u64,
    ended_ms: u64,
}

pub fn boot_id() -> String {
    let id = fs::read_to_string(BOOT_ID).unwrap_or_default();
    id.trim().to_owned()
}

/// Add one; `path` is the song's place in the synced folder.
pub fn add(data: &Path, boot: &str, path: &str, heard: &Heard) -> io::Result<()> {
    let line = Line {
        id: line_id(boot, heard.started_ms, heard.entry),
        path,
        duration_ms: heard.duration_ms,
        left_at_ms: heard.left_at_ms,
        end: match heard.end {
            End::Finished => "finished",
            End::Next => "next",
            End::Other => "other",
        },
        boot,
        started_ms: heard.started_ms,
        ended_ms: heard.ended_ms,
    };
    let mut text = serde_json::to_string(&line)?;
    text.push('\n');
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(data.join("listens"))?;
    let size = file.metadata()?.len();
    if size + text.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::StorageFull.into());
    }
    // A line cut off by a power loss must not take this one with it.
    if size > 0 {
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            text.insert(0, '\n');
        }
    }
    file.write_all(text.as_bytes())
}

/// The file for the program, which removes it once taken in; new songs begin another one.
pub fn hand_over(data: &Path) -> Option<PathBuf> {
    let given = data.join("listens.sync");
    // Left by a sync that did not get to it: that one goes first.
    if !given.is_file() {
        fs::rename(data.join("listens"), &given).ok()?;
    }
    Some(given)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(started_ms: u64) -> Heard {
        Heard {
            path: "/media/sd/Ponticello/Music/a.mp3".into(),
            entry: 7,
            duration_ms: 200_000,
            left_at_ms: 9_000,
            end: End::Next,
            started_ms,
            ended_ms: started_ms + 9_000,
        }
    }
    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("listens-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn an_id_is_one_the_computer_takes() {
        let taken =
            |id: &str| id.len() == 32 && id.bytes().all(|b| b"0123456789abcdef".contains(&b));
        let boot = "48C5699e-d492-44d0-97c6-507416b86469";
        let ids = [
            (boot, 5, 7),
            (boot, 6, 7),
            (boot, 5, 8),
            ("31bb533e", 5, 7),
            ("", 5, 7),
        ]
        .map(|(boot, at, entry)| line_id(boot, at, entry));
        assert!(ids.iter().all(|id| taken(id)), "{ids:?}");
        assert!(taken(&line_id(boot, u64::MAX, u64::MAX)));
        let all: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(all.len(), ids.len());
    }

    #[test]
    fn a_line_has_what_the_program_reads() {
        let data = folder("line");
        add(&data, "b1", "Music/a.mp3", &heard(5)).unwrap();
        assert_eq!(
            fs::read_to_string(data.join("listens")).unwrap(),
            concat!(
                r#"{"id":"0000000000b100000000000500000007","path":"Music/a.mp3","#,
                r#""duration_ms":200000,"left_at_ms":9000,"end":"next","#,
                r#""boot":"b1","started_ms":5,"ended_ms":9005}"#,
                "\n"
            )
        );
    }

    #[test]
    fn a_torn_line_spoils_only_itself() {
        let data = folder("torn");
        fs::write(data.join("listens"), "{\"id\":\"b0").unwrap();
        add(&data, "b1", "a", &heard(5)).unwrap();
        let text = fs::read_to_string(data.join("listens")).unwrap();
        assert!(text.starts_with("{\"id\":\"b0\n{\"id\":\"0000000000b1") && text.ends_with("}\n"));
    }

    #[test]
    fn songs_heard_during_a_sync_wait_for_the_next_one() {
        let data = folder("handover");
        assert_eq!(hand_over(&data), None);
        add(&data, "b1", "a", &heard(1)).unwrap();
        let given = hand_over(&data).unwrap();
        add(&data, "b1", "a", &heard(2)).unwrap();
        assert_eq!(hand_over(&data).as_ref(), Some(&given));
        assert!(fs::read_to_string(&given)
            .unwrap()
            .contains("\"started_ms\":1,"));
        fs::remove_file(&given).unwrap();
        assert!(hand_over(&data).is_some());
        assert!(fs::read_to_string(&given)
            .unwrap()
            .contains("\"started_ms\":2,"));
    }

    #[test]
    fn the_file_has_an_end() {
        let data = folder("full");
        fs::write(data.join("listens"), vec![b'\n'; MAX_BYTES as usize]).unwrap();
        assert!(add(&data, "b1", "a", &heard(1)).is_err());
    }
}
