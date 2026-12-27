//! The songs heard since the last sync, one JSON line each, for the program that syncs music.
use reborn_core::listen::{End, Heard};
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// About 20,000 songs; a computer that never comes back must not fill the storage.
const MAX_BYTES: u64 = 5 << 20;
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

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
        id: format!("{boot}:{}:{}", heard.started_ms, heard.entry),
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
    fn a_line_has_what_the_program_reads() {
        let data = folder("line");
        add(&data, "b1", "Music/a.mp3", &heard(5)).unwrap();
        assert_eq!(
            fs::read_to_string(data.join("listens")).unwrap(),
            concat!(
                r#"{"id":"b1:5:7","path":"Music/a.mp3","duration_ms":200000,"left_at_ms":9000,"#,
                r#""end":"next","boot":"b1","started_ms":5,"ended_ms":9005}"#,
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
        assert!(text.starts_with("{\"id\":\"b0\n{\"id\":\"b1:5:7\"") && text.ends_with("}\n"));
    }

    #[test]
    fn songs_heard_during_a_sync_wait_for_the_next_one() {
        let data = folder("handover");
        assert_eq!(hand_over(&data), None);
        add(&data, "b1", "a", &heard(1)).unwrap();
        let given = hand_over(&data).unwrap();
        add(&data, "b1", "a", &heard(2)).unwrap();
        assert_eq!(hand_over(&data).as_ref(), Some(&given));
        assert!(fs::read_to_string(&given).unwrap().contains("b1:1:7"));
        fs::remove_file(&given).unwrap();
        assert!(hand_over(&data).is_some());
        assert!(fs::read_to_string(&given).unwrap().contains("b1:2:7"));
    }

    #[test]
    fn the_file_has_an_end() {
        let data = folder("full");
        fs::write(data.join("listens"), vec![b'\n'; MAX_BYTES as usize]).unwrap();
        assert!(add(&data, "b1", "a", &heard(1)).is_err());
    }
}
