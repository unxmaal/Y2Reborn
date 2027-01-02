//! The star ratings for the program that syncs music, and those it brings: a JSON line for a song.
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

/// More is refused: a library of 100,000 songs stays below.
const MAX_BYTES: u64 = 16 << 20;
const MAX_LINES: usize = 100_000;
const TOP: u8 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Own<'a> {
    /// The song's place in the synced folder.
    pub path: &'a str,
    /// 0: taken away. A song nobody rated has no line.
    pub rating: u8,
    /// The one last taken from the computer.
    pub mac: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Came {
    pub path: String,
    pub rating: u8,
    pub mac: u8,
    /// What the player said before.
    pub was: Option<u8>,
}
impl Came {
    fn sound(&self) -> bool {
        let mut parts = Path::new(&self.path).components();
        let inside = parts.all(|part| matches!(part, Component::Normal(_)));
        inside && !self.path.is_empty() && self.rating.max(self.mac) <= TOP
    }
}

/// What the program brought.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Brought {
    pub came: Vec<Came>,
    /// There was more than these: too much, or its end is missing.
    pub cut: bool,
}

/// The list for the program, and the place for its answer, where nothing is left of an older one.
pub fn hand_over<'a>(
    data: &Path,
    own: impl Iterator<Item = Own<'a>>,
) -> io::Result<(PathBuf, PathBuf)> {
    let (list, answer) = (data.join("stars"), data.join("stars-out"));
    if let Err(e) = fs::remove_file(&answer) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    let mut file = BufWriter::new(File::create(&list)?);
    for line in own {
        serde_json::to_writer(&mut file, &line)?;
        file.write_all(b"\n")?;
    }
    file.flush()?;
    Ok((list, answer))
}

/// What the program brought, without the lines that make no sense; nothing if it is too much.
fn read(path: &Path) -> Brought {
    let mut answer = Brought::default();
    let Some(meta) = fs::symlink_metadata(path).ok().filter(|m| m.is_file()) else {
        return answer;
    };
    // Until the last line has ended well.
    answer.cut = true;
    let fits = meta.len() <= MAX_BYTES;
    let Some(file) = fits.then(|| File::open(path).ok()).flatten() else {
        return answer;
    };
    let mut file = BufReader::new(file.take(MAX_BYTES));
    let mut line = vec![];
    for _ in 0..MAX_LINES {
        line.clear();
        // Without its end the line was cut short.
        if file.read_until(b'\n', &mut line).is_err() || line.last() != Some(&b'\n') {
            answer.cut = !line.is_empty();
            return answer;
        }
        answer
            .came
            .extend(serde_json::from_slice(&line).ok().filter(Came::sound));
    }
    answer.cut = file.fill_buf().map_or(true, |more| !more.is_empty());
    answer
}

/// `read` beside the player: a large file takes a while.
pub fn read_soon(path: PathBuf) -> Receiver<Brought> {
    let (tell, answer) = channel();
    // Without a thread nobody tells, which counts as nothing brought.
    let _ = std::thread::Builder::new()
        .name("stars".into())
        .spawn(move || tell.send(read(&path)));
    answer
}

#[cfg(test)]
#[path = "stars_tests.rs"]
mod tests;
