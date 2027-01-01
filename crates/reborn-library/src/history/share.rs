//! The copy of the history for an app with the permission `listening`: which songs there are and
//! what was played, nothing else. Hearts, Less Like This, playlists, the wishlist, where a song was
//! played from and plays taken from Last.fm stay here. Its lines are described in Y2Linux
//! docs/developer/PROGRAMS.md; the platform opens the file for the app, the SDK reads it.
use super::{err, History};
use reborn_core::{
    listening::{learns_from, Began, Ended, Song},
    recommend::keys,
    Track,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// Where an app finds the storages, and where they are.
const STORAGES: [(&str, &str); 2] = [("internal", "/media/internal/music"), ("sd", "/media/sd")];

/// What the copy says about the player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shared {
    /// Seconds ahead of UTC.
    pub zone: i32,
    /// Learn from What I Play is on.
    pub recording: bool,
}

impl History {
    /// Writes the copy to `to`. There is a whole one or none: an old one goes first.
    pub fn share(&self, tracks: &[Track], about: Shared, to: &Path) -> Result<(), String> {
        unshare(to);
        let written = self.write_share(tracks, about, &beside(to));
        let done = written.and_then(|()| fs::rename(beside(to), to).map_err(|e| e.to_string()));
        if done.is_err() {
            unshare(to);
        }
        done
    }

    fn write_share(&self, tracks: &[Track], about: Shared, to: &Path) -> Result<(), String> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)
            .map_err(|e| e.to_string())?;
        let mut out = BufWriter::with_capacity(1 << 16, file);
        let Shared { zone, recording } = about;
        let said = |e: io::Error| e.to_string();
        writeln!(out, "y2-listening\t1\t{zone}\t{}", u8::from(recording)).map_err(said)?;
        let plays = self.played()?;
        let places = self.share_songs(tracks, &plays, &mut out)?;
        write_plays(&mut out, &plays, &places).map_err(said)?;
        out.write_all(b"end\n").map_err(said)?;
        out.flush().map_err(said)
    }

    /// The songs on the player with their tags as they are now, then those played before that are
    /// gone. Returns where each of the history's songs stands.
    fn share_songs(
        &self,
        tracks: &[Track],
        plays: &[Played],
        out: &mut impl Write,
    ) -> Result<HashMap<i64, usize>, String> {
        let mut count = 0;
        let mut by_path = HashMap::new();
        let here: Vec<Song> = tracks
            .iter()
            .filter(|t| learns_from(t))
            .map(Song::of)
            .collect();
        for song in &here {
            write_song(out, song, &path_for_apps(&song.path)).map_err(|e| e.to_string())?;
            by_path.insert(song.path.as_str(), count);
            count += 1;
        }
        let (mut places, mut moved) = (HashMap::new(), Vec::new());
        let played: HashSet<i64> = plays.iter().map(|p| p.song).collect();
        for (id, song) in self.songs()? {
            if !played.contains(&id) {
                continue;
            }
            match by_path.get(song.path.as_str()) {
                Some(&place) => {
                    places.insert(id, place);
                }
                None => moved.push((id, song)),
            }
        }
        // Its file may have another name now: the same song of the same album, as `song_row` finds it.
        let by_work: HashMap<(u64, &str), usize> = if moved.is_empty() {
            HashMap::new()
        } else {
            let works = here.iter().enumerate().rev();
            works
                .map(|(i, s)| ((keys::work(&s.artist, &s.title), s.album.as_str()), i))
                .collect()
        };
        for (id, song) in moved {
            let work = keys::work(&song.artist, &song.title);
            let place = by_work.get(&(work, song.album.as_str())).copied();
            if place.is_none() {
                write_song(out, &song, "").map_err(|e| e.to_string())?;
            }
            places.insert(id, place.unwrap_or(count));
            count += usize::from(place.is_none());
        }
        Ok(places)
    }

    /// What was played on this player, oldest first; those without a time come before the others.
    /// Read in the order of the file and sorted here: by way of the index every play of a
    /// long history would be a jump in the file.
    fn played(&self) -> Result<Vec<Played>, String> {
        let mut query = self
            .c
            .prepare(
                "SELECT song,at,zone_min,heard_ms,ended FROM plays WHERE began<>?1 ORDER BY id",
            )
            .map_err(err)?;
        let plays = query
            .query_map([Began::Imported.code()], |r| {
                Ok(Played {
                    song: r.get(0)?,
                    at: r.get::<_, i64>(1)?.max(0),
                    zone_min: r.get(2)?,
                    heard_ms: r.get(3)?,
                    ended: Ended::from_code(r.get(4)?),
                })
            })
            .map_err(err)?;
        let mut plays: Vec<Played> = plays.collect::<Result<_, _>>().map_err(err)?;
        plays.sort_by_key(|p| p.at);
        Ok(plays)
    }
}

/// A play as the copy needs it: there may be 300,000.
struct Played {
    song: i64,
    at: i64,
    zone_min: i16,
    heard_ms: u32,
    ended: Ended,
}

fn write_plays(
    out: &mut impl Write,
    plays: &[Played],
    places: &HashMap<i64, usize>,
) -> io::Result<()> {
    for play in plays {
        if let Some(place) = places.get(&play.song) {
            let (at, heard) = (play.at, play.heard_ms / 1000);
            let (zone, end) = (i32::from(play.zone_min) * 60, end_for_apps(play.ended));
            writeln!(out, "play\t{place}\t{at}\t{zone}\t{heard}\t{end}")?;
        }
    }
    Ok(())
}

/// No copy is left for an app, nor a part of one.
pub fn unshare(at: &Path) {
    for path in [at, &beside(at)] {
        let _ = fs::remove_file(path);
    }
}

fn beside(path: &Path) -> PathBuf {
    path.with_extension("new")
}

/// 0 says nothing about the song, 1 it was finished, 2 another one was wanted. Previous goes back
/// to hear something again, this song too.
fn end_for_apps(ended: Ended) -> u8 {
    match ended {
        Ended::Stopped | Ended::Previous => 0,
        Ended::Finished => 1,
        Ended::Next | Ended::Chosen => 2,
    }
}

/// The file as an app with `files` asks for it, or "" for one it couldn't name.
fn path_for_apps(path: &str) -> String {
    let named = STORAGES.iter().find_map(|(name, folder)| {
        let rest = path.strip_prefix(folder)?.strip_prefix('/')?;
        Some(format!("{name}/{rest}"))
    });
    named
        .filter(|path| !path.contains(char::is_control))
        .unwrap_or_default()
}

fn write_song(out: &mut impl Write, song: &Song, path: &str) -> io::Result<()> {
    out.write_all(b"song")?;
    for tag in [
        &song.artist,
        &song.title,
        &song.album,
        &song.album_artist,
        &song.genre,
    ] {
        out.write_all(b"\t")?;
        // A tab or a new line would begin another field.
        if tag.contains(char::is_control) {
            out.write_all(tag.replace(char::is_control, " ").as_bytes())?;
        } else {
            out.write_all(tag.as_bytes())?;
        }
    }
    let year = if song.year <= 9999 { song.year } else { 0 };
    writeln!(out, "\t{path}\t{year}\t{}", song.duration_ms / 1000)
}

#[cfg(test)]
#[path = "share_tests.rs"]
mod tests;
