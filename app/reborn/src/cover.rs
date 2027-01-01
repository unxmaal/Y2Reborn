//! A song's cover: which picture it is and where it lies. One rule for every kind of media and
//! every screen: the cover worker (`artwork`) asks it for list thumbnails, Cover Flow's centre and
//! Now Playing alike.
//!
//! The first of these that decodes:
//!
//! 1. An album's or a book's: a picture of its folder (`cover.jpg`), one named like the file, the
//!    one inside the file. Where the folder is not the file's alone (a film, a podcast episode,
//!    several albums in one folder, Y2Reborn #323) what belongs to the file comes first: one named
//!    like it, the one inside it, then the folder's.
//! 2. The folder above, when this one is only a part (`CD1`, `Season 2`).
//! 3. A film: one of its pictures.
//! 4. Another song of the album or part of the book that has one (`Track::album_covers`).
use reborn_core::{albums::CoverSong, books, Track};
use reborn_media::{
    damaged_external_artwork, external_artwork, folder_pictures, video_thumbnail, Cancel,
    FolderPictures, MediaFile,
};
use reborn_platform::storage::{pin_track, PinnedSidecar, PinnedTrack};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub source: String,
    pub id: i64,
    path: PathBuf,
    size: u64,
    mtime: i64,
    mount: Option<u64>,
    embedded: bool,
    /// Its folder holds other things too, and the folder's picture may be theirs.
    shared: bool,
    /// A film whose pictures this player decodes.
    film: bool,
    others: Option<Arc<[CoverSong]>>,
    music: PathBuf,
}
impl Key {
    pub fn new(track: &Track, mount: Option<u64>, music: &Path) -> Self {
        Self {
            source: track.source_id.clone(),
            id: track.id,
            path: track.path.clone(),
            size: track.size,
            mtime: track.mtime,
            mount,
            embedded: track.artwork,
            shared: track.shared_folder || track.podcast || track.is_video(),
            film: track.is_video() && track.video_playable(),
            others: track.album_covers.clone(),
            music: music.into(),
        }
    }
    /// The key of another song of this one's album, for its picture alone.
    fn other(&self, song: &CoverSong) -> Self {
        Self {
            path: song.path.clone(),
            size: song.size,
            mtime: song.mtime,
            embedded: song.artwork,
            others: None,
            ..self.clone()
        }
    }
    fn others(&self) -> impl Iterator<Item = Self> + '_ {
        let songs = self.others.as_deref().unwrap_or_default();
        songs
            .iter()
            .filter(|song| song.path != self.path)
            .map(|song| self.other(song))
    }
    /// Size and modification time of the file, part of a cache file's name.
    pub(crate) fn revision(&self) -> (u64, i64) {
        (self.size, self.mtime)
    }
    /// The pictures in `folder`, where the file lies.
    fn beside(&self, folder: &Path) -> FolderPictures {
        let name = self.path.file_name().unwrap_or_default();
        folder_pictures(folder, &name.to_string_lossy(), self.shared).unwrap_or_default()
    }
    /// Whether the file's folder is only a part, and the folder above may have the cover.
    fn in_part(&self) -> bool {
        let folder = self.path.parent().and_then(Path::file_name);
        folder.is_some_and(|name| books::part_folder(&name.to_string_lossy()))
    }
    /// The image files its cover may come from as they are now, in order.
    fn picture_files(&self) -> Vec<PathBuf> {
        let path = self.music.join(&self.path);
        let Some(folder) = path.parent() else {
            return vec![];
        };
        let here = self.beside(folder);
        let (first, second) = match self.shared {
            true => (here.beside, here.folder),
            false => (here.folder, here.beside),
        };
        let mut files: Vec<PathBuf> = first
            .iter()
            .chain(&second)
            .map(|n| folder.join(n))
            .collect();
        if let Some(above) = folder.parent().filter(|_| self.in_part()) {
            files.extend(above_pictures(above).iter().map(|n| above.join(n)));
        }
        files
    }
    /// Those image files (names, sizes, modification times; 0 for none), part of a cache file's
    /// name: a `cover.jpg` deleted, added or replaced changes it while the song files stay the
    /// same, and the old thumbnail stayed in Cover Flow (Y2Reborn #105). One folder listing per
    /// thumbnail, on the worker thread; more only for a song that has no picture of its own.
    pub(crate) fn folder_revision(&self) -> u64 {
        let mut files = self.picture_files();
        if files.is_empty() && !self.embedded {
            for other in self.others() {
                files.extend(other.picture_files());
                files.push(other.music.join(&other.path));
            }
        }
        if files.is_empty() {
            return 0;
        }
        // FNV-1a: the same value on every run and every Rust version.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for file in files {
            let (size, modified) = std::fs::metadata(&file)
                .map(|m| {
                    let modified = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos());
                    (m.len(), modified)
                })
                .unwrap_or((0, 0));
            add(file.file_name().unwrap_or_default().as_encoded_bytes());
            add(&size.to_le_bytes());
            add(&modified.to_le_bytes());
        }
        // Another order of the two gives another picture from the same files.
        let own_first = self.shared && self.embedded;
        if own_first { !hash } else { hash }.max(1)
    }
    /// The cover as `side` x `side` RGBA, if the file is still the one this key names.
    pub fn load_cover(&self, side: usize, cancel: &Cancel) -> Option<Vec<u8>> {
        let source = self.pin()?;
        let pixels = load(self, &source, side, cancel).filter(|v| v.len() == side * side * 4)?;
        source.is_current().then_some(pixels)
    }
    pub(crate) fn pin(&self) -> Option<Arc<PinnedTrack>> {
        let track = Track {
            source_id: self.source.clone(),
            path: self.path.clone(),
            ..Default::default()
        };
        let pin = pin_track(&track, &self.music).ok()?;
        (pin.mount_id() == self.mount
            && pin.matches_revision(self.size, self.mtime)
            && pin.is_current())
        .then(|| Arc::new(pin))
    }
}

/// The pictures of the folder above a part; its only image counts unless a file has its name.
fn above_pictures(folder: &Path) -> Vec<String> {
    folder_pictures(folder, "", true).unwrap_or_default().folder
}

pub(crate) fn load(
    key: &Key,
    source: &PinnedTrack,
    side: usize,
    cancel: &Cancel,
) -> Option<Vec<u8>> {
    let _cpu_hint = reborn_platform::workload::CpuWorkloadLease::acquire_workload_hint(
        reborn_platform::workload::Class::ArtworkDecode,
    );
    // A damaged cover is better than none, but never hides a whole one.
    let whole = find(
        key,
        source,
        Search {
            side,
            cancel,
            damaged: false,
        },
    );
    whole.or_else(|| {
        find(
            key,
            source,
            Search {
                side,
                cancel,
                damaged: true,
            },
        )
    })
}

fn find(key: &Key, source: &PinnedTrack, search: Search<'_>) -> Option<Vec<u8>> {
    let Search {
        side,
        cancel,
        damaged,
    } = search;
    let here = key.beside(&source.sidecar_directory());
    let beside = || search.image(&here.beside, |name| source.open_sidecar(name));
    let folder = || search.image(&here.folder, |name| source.open_sidecar(name));
    let inside = || key.embedded.then(|| search.inside(source))?;
    let found = if key.shared {
        beside().or_else(inside).or_else(folder)
    } else {
        folder().or_else(beside).or_else(inside)
    };
    let above = || {
        let names = above_pictures(&source.directory_above().filter(|_| key.in_part())?);
        search.image(&names, |name| source.open_above(name))
    };
    let frame = || {
        let wanted = key.film && !damaged && !cancel.is_cancelled();
        wanted.then(|| video_thumbnail(source.path(), side as u32).ok())?
    };
    let other = || key.others().find_map(|song| search.other(&song));
    found.or_else(above).or_else(frame).or_else(other)
}

/// One cover being looked for: its size, and the request's end.
#[derive(Clone, Copy)]
struct Search<'a> {
    side: usize,
    cancel: &'a Cancel,
    /// Take a picture that is cut short or corrupt, as far as it goes.
    damaged: bool,
}
impl Search<'_> {
    /// The first of the images `names` that opens and decodes.
    fn image(
        &self,
        names: &[String],
        open: impl Fn(&str) -> Result<PinnedSidecar, String>,
    ) -> Option<Vec<u8>> {
        let decode = match self.damaged {
            true => damaged_external_artwork,
            false => external_artwork,
        };
        names
            .iter()
            .take_while(|_| !self.cancel.is_cancelled())
            .filter_map(|name| open(name).ok())
            .find_map(|file| decode(file.path(), self.side as u32).ok())
    }
    /// The picture inside the file.
    fn inside(&self, source: &PinnedTrack) -> Option<Vec<u8>> {
        if self.cancel.is_cancelled() {
            return None;
        }
        let mut media = MediaFile::open(source.path(), self.cancel.clone()).ok()?;
        match self.damaged {
            true => media.damaged_artwork(self.side as u32).ok(),
            false => media.artwork(self.side as u32).ok(),
        }
    }
    /// The picture of another song of the album, from its file or its folder.
    fn other(&self, song: &Key) -> Option<Vec<u8>> {
        if self.cancel.is_cancelled() {
            return None;
        }
        find(song, &*song.pin()?, *self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reborn_graphics::ART_SIZE;
    /// The folder's cover of a pinned song without a picture of its own.
    fn folder(pinned: &PinnedTrack) -> Option<Vec<u8>> {
        let key = Key::new(&Track::default(), None, Path::new("/"));
        load(&key, pinned, ART_SIZE, &Cancel::new().unwrap())
    }
    #[test]
    fn pinned_sidecars_keep_case_fallback_and_parent_identity_without_following_links() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("reborn-pinned-art-{}", std::process::id()));
        let moved = root.with_extension("moved");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&moved);
        std::fs::create_dir(&root).unwrap();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures");
        std::fs::copy(fixtures.join("tone.flac"), root.join("song.flac")).unwrap();
        std::fs::write(root.join("CoVeR.jpg"), b"corrupt cover").unwrap();
        std::fs::copy(
            fixtures.join("artwork-external.png"),
            root.join("FoLdEr.PNG"),
        )
        .unwrap();
        symlink(
            fixtures.join("artwork-external.jpg"),
            root.join("album.jpg"),
        )
        .unwrap();
        let track = Track {
            source_id: "internal".into(),
            path: root.join("song.flac"),
            ..Default::default()
        };
        let pinned = reborn_platform::storage::pin_track(&track, &root).unwrap();
        let expected = external_artwork(&root.join("FoLdEr.PNG"), ART_SIZE as u32).unwrap();
        assert_eq!(folder(&pinned).unwrap(), expected);
        assert!(pinned.open_sidecar("album.jpg").is_err());
        std::fs::rename(&root, &moved).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::copy(
            fixtures.join("artwork-external.jpg"),
            root.join("cover.jpg"),
        )
        .unwrap();
        assert_eq!(folder(&pinned).unwrap(), expected);
        std::fs::remove_file(moved.join("FoLdEr.PNG")).unwrap();
        assert!(folder(&pinned).is_none());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(moved).unwrap();
    }
    /// A folder of files copied from the fixtures (`name`, `fixture`), gone when dropped.
    struct Shelf(PathBuf);
    impl Drop for Shelf {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Shelf {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let root = std::env::temp_dir().join(format!("reborn-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let shelf = Self(root);
            std::fs::create_dir_all(&shelf.0).unwrap();
            files.iter().for_each(|(name, from)| shelf.add(name, from));
            shelf
        }
        fn add(&self, name: &str, fixture: &str) {
            let to = self.0.join(name);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(fixtures().join(fixture), to).unwrap();
        }
        fn track(&self, name: &str, album: &str, artwork: bool) -> Track {
            let path = self.0.join(name);
            let meta = std::fs::metadata(&path).unwrap();
            let modified = meta.modified().unwrap();
            let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
            let film = name.ends_with(".mp4");
            let mut track = Track {
                source_id: "internal".into(),
                filename: name.rsplit('/').next().unwrap().into(),
                path,
                album: album.into(),
                artwork,
                size: meta.len(),
                mtime: since.as_nanos() as i64,
                codec: if film { "h264/aac" } else { "flac" }.into(),
                ..Default::default()
            };
            books::mark(&mut track);
            track
        }
        fn cover(&self, track: &Track) -> Option<Vec<u8>> {
            Key::new(track, None, &self.0).load_cover(SIDE, &Cancel::new().unwrap())
        }
        fn revision(&self, track: &Track) -> u64 {
            Key::new(track, None, &self.0).folder_revision()
        }
    }
    const SIDE: usize = 64;
    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures")
    }
    fn image(name: &str) -> Option<Vec<u8>> {
        external_artwork(&fixtures().join(name), SIDE as u32).ok()
    }
    /// The picture inside a fixture.
    fn inside(name: &str) -> Option<Vec<u8>> {
        let mut media = MediaFile::open(&fixtures().join(name), Cancel::new().unwrap()).unwrap();
        media.artwork(SIDE as u32).ok()
    }
    const JPG: &str = "artwork-external.jpg";
    const PNG: &str = "artwork-external.png";

    #[test]
    fn a_film_shows_its_poster_then_its_folders_then_a_frame() {
        let files = [("Film.mp4", "film-h264.mp4"), ("Two.mp4", "film-h264.mp4")];
        let shelf = Shelf::new("film", &files);
        let (film, two) = (
            shelf.track("Film.mp4", "", true),
            shelf.track("Two.mp4", "", true),
        );
        let frame = video_thumbnail(&film.path, SIDE as u32).ok();
        assert!(frame.is_some());
        assert_eq!(shelf.cover(&film), frame);
        shelf.add("Film.jpg", JPG);
        assert_eq!(shelf.cover(&film), image(JPG));
        assert_eq!(
            shelf.cover(&two),
            frame,
            "another film's poster is not its own"
        );
        shelf.add("folder.png", PNG);
        assert_eq!(shelf.cover(&film), image(JPG));
        assert_eq!(shelf.cover(&two), image(PNG));
        // A film this player cannot show gives no frame, but its poster.
        let mut hevc = shelf.track("Film.mp4", "", false);
        hevc.codec = "hevc/aac".into();
        assert_eq!(shelf.cover(&hevc), image(JPG));
    }

    #[test]
    fn an_episode_shows_its_own_picture_before_its_shows() {
        let files = [
            ("Podcasts/Show/1.flac", "artwork-jpeg.flac"),
            ("Podcasts/Show/2.flac", "tone.flac"),
            ("Podcasts/Show/cover.png", PNG),
        ];
        let shelf = Shelf::new("episode", &files);
        let (one, two) = (
            shelf.track("Podcasts/Show/1.flac", "Show", true),
            shelf.track("Podcasts/Show/2.flac", "Show", false),
        );
        assert!(one.podcast && two.podcast);
        assert_ne!(inside("artwork-jpeg.flac"), image(PNG));
        assert_eq!(shelf.cover(&one), inside("artwork-jpeg.flac"));
        assert_eq!(shelf.cover(&two), image(PNG));
    }

    #[test]
    fn a_part_takes_the_cover_from_the_folder_above() {
        let files = [
            ("Album/CD1/1.flac", "tone.flac"),
            ("Album/Live/1.flac", "tone.flac"),
            ("Album/cover.jpg", JPG),
        ];
        let shelf = Shelf::new("above", &files);
        let disc = shelf.track("Album/CD1/1.flac", "Album", false);
        let before = shelf.revision(&disc);
        assert_eq!(shelf.cover(&disc), image(JPG));
        // Any other folder is a thing of its own.
        assert_eq!(
            shelf.cover(&shelf.track("Album/Live/1.flac", "Live", false)),
            None
        );
        // Its own folder's comes first, and the kept thumbnail notices.
        shelf.add("Album/CD1/cover.png", PNG);
        assert_eq!(shelf.cover(&disc), image(PNG));
        assert_ne!(shelf.revision(&disc), before);
    }

    #[test]
    fn a_song_without_a_picture_shows_its_albums() {
        // Y2Reborn #414: Now Playing showed the note for the songs of an album that had none.
        let files = [
            ("Album/1.flac", "tone.flac"),
            ("Album/2.flac", "artwork-jpeg.flac"),
            ("Other/1.flac", "tone.flac"),
            ("Other 2/1.flac", "tone.flac"),
            ("Other 2/cover.jpg", JPG),
        ];
        let shelf = Shelf::new("album", &files);
        let mut tracks = [
            shelf.track("Album/1.flac", "Album", false),
            shelf.track("Album/2.flac", "Album", true),
            shelf.track("Other/1.flac", "Other", false),
            shelf.track("Other 2/1.flac", "Other", false),
        ];
        assert_eq!(shelf.cover(&tracks[0]), None, "nothing known of its album");
        reborn_core::albums::mark_covers(&mut tracks);
        assert_eq!(shelf.cover(&tracks[0]), inside("artwork-jpeg.flac"));
        assert_eq!(shelf.cover(&tracks[2]), image(JPG), "its other folder's");
        // The kept thumbnail is made again when that picture goes.
        let before = shelf.revision(&tracks[2]);
        std::fs::remove_file(shelf.0.join("Other 2/cover.jpg")).unwrap();
        assert_ne!(shelf.revision(&tracks[2]), before);
        assert_eq!(shelf.cover(&tracks[2]), None);
        // A changed file is not the one the library knows: not read.
        std::fs::copy(fixtures().join("artwork.flac"), &tracks[1].path).unwrap();
        assert_eq!(shelf.cover(&tracks[0]), None);
    }

    #[test]
    fn a_damaged_cover_shows_only_where_there_is_no_whole_one() {
        let files = [
            ("Album/1.flac", "tone.flac"),
            ("Album/2.flac", "artwork-jpeg.flac"),
        ];
        let shelf = Shelf::new("damaged", &files);
        let whole = std::fs::read(fixtures().join("covers/baseline.jpg")).unwrap();
        let file = shelf.0.join("Album/cover.jpg");
        std::fs::write(&file, &whole[..whole.len() / 2]).unwrap();
        let part = damaged_external_artwork(&file, SIDE as u32).unwrap();
        let song = shelf.track("Album/1.flac", "Album", false);
        assert!(shelf.cover(&song) == Some(part), "the only cover");
        let own = shelf.cover(&shelf.track("Album/2.flac", "Album", true));
        assert!(own == inside("artwork-jpeg.flac"), "the song's own");
    }
}
