//! The photos on the player: every folder with pictures under Photos, and under DCIM on the card.
//! Only names, sizes and times are read here; the pictures are nobody's word (`photo_helper`).
use crate::{MediaSource, Source};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::UNIX_EPOCH,
};

/// More are not listed: a camera's card holds far fewer.
const MAX_ALBUMS: usize = 300;
const MAX_IN_ALBUM: usize = 5_000;
const MAX_PHOTOS: usize = 20_000;
const MAX_DEPTH: usize = 4;
const ENDINGS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "heic", "heif"];

/// A volume that is looked through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub source: String,
    pub mount: Option<u64>,
    pub path: PathBuf,
    pub card: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub name: String,
    pub path: PathBuf,
    /// Another one once the file changes.
    pub key: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Album {
    /// No name in it: it is saved with the page.
    pub key: String,
    pub name: String,
    pub card: bool,
    pub photos: Vec<Photo>,
}

pub fn roots(sources: &[Source]) -> Vec<Root> {
    let online = sources.iter().filter(|s| s.online);
    online
        .map(|s| Root {
            source: s.id.clone(),
            mount: s.mount_id,
            path: s.root.clone(),
            card: !matches!(s.kind, MediaSource::Internal),
        })
        .collect()
}

/// Whether there is any picture at all.
pub fn any(roots: &[Root], stop: &AtomicBool) -> bool {
    let mut found = false;
    walk(roots, stop, &mut |_, _, files| {
        found = !files.is_empty();
        !found
    });
    found
}

/// The albums, the player's own first, by name; `None` if stopped.
pub fn list(roots: &[Root], stop: &AtomicBool) -> Option<Vec<Album>> {
    let (mut albums, mut left) = (vec![], MAX_PHOTOS);
    walk(roots, stop, &mut |root, folder, mut files| {
        if files.is_empty() {
            return true;
        }
        files.sort_by_cached_key(|f| natural(&f.file_name().unwrap_or_default().to_string_lossy()));
        files.truncate(MAX_IN_ALBUM.min(left));
        left -= files.len();
        let files = files
            .into_iter()
            .take_while(|_| !stop.load(Ordering::Relaxed));
        let photos: Vec<Photo> = files.map(|path| photo(root, path)).collect();
        let inside = folder.strip_prefix(&root.path).unwrap_or(folder);
        let mut key = Fnv::of(&root.source);
        key.feed(inside.as_os_str().as_encoded_bytes());
        albums.push(Album {
            key: format!("{:016x}", key.0),
            name: name(folder),
            card: root.card,
            photos,
        });
        left > 0 && albums.len() < MAX_ALBUMS
    });
    (!stop.load(Ordering::Relaxed)).then_some(albums)
}

fn photo(root: &Root, path: PathBuf) -> Photo {
    let meta = fs::symlink_metadata(&path).ok();
    let time = meta.as_ref().and_then(|m| m.modified().ok());
    let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let mut key = Fnv::of(&root.source);
    key.feed(path.as_os_str().as_encoded_bytes());
    key.feed(&meta.map_or(0, |m| m.len()).to_le_bytes());
    key.feed(&time.map_or(0, |t| t.as_nanos()).to_le_bytes());
    Photo {
        name: name(&path),
        // Below the bit that marks a station's logo.
        key: key.0 >> 1,
        path,
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

type Visit<'a> = dyn FnMut(&Root, &Path, Vec<PathBuf>) -> bool + 'a;

/// Every folder in order with the pictures in it, until `visit` says no.
fn walk(roots: &[Root], stop: &AtomicBool, visit: &mut Visit) {
    let mut roots: Vec<&Root> = roots.iter().collect();
    roots.sort_by_key(|r| r.card);
    for root in roots {
        let (mut tops, _) = entries(&root.path, stop);
        tops.retain(|t| {
            let is = |wanted: &str| name(t).eq_ignore_ascii_case(wanted);
            is("Photos") || (root.card && is("DCIM"))
        });
        // The last is taken first.
        let mut open: Vec<(PathBuf, usize)> = tops.into_iter().rev().map(|t| (t, 1)).collect();
        while let Some((folder, depth)) = open.pop() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let (inner, files) = entries(&folder, stop);
            if depth < MAX_DEPTH && open.len() < MAX_ALBUMS {
                open.extend(inner.into_iter().rev().map(|f| (f, depth + 1)));
            }
            if !visit(root, &folder, files) {
                return;
            }
        }
    }
}

/// The folders by name and the pictures as they come. No link is followed.
fn entries(folder: &Path, stop: &AtomicBool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut folders, mut files) = (vec![], vec![]);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let (kind, path) = (entry.file_type(), entry.path());
        let Some(kind) = kind.ok().filter(|_| !hidden(&entry)) else {
            continue;
        };
        if kind.is_dir() {
            folders.push(path);
        } else if kind.is_file() && is_picture(&path) {
            files.push(path);
        }
    }
    folders.sort_by_cached_key(|f| natural(&name(f)));
    (folders, files)
}

fn hidden(entry: &fs::DirEntry) -> bool {
    entry.file_name().as_encoded_bytes().starts_with(b".")
}

fn is_picture(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    ending.is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// `name` for sorting: "IMG_9" before "IMG_10", large and small letters alike.
fn natural(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 16);
    let mut digits = String::new();
    for c in name.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{:0>20}", digits.trim_start_matches('0')));
            digits.clear();
        }
        out.extend(c.to_lowercase());
    }
    out
}

struct Fnv(u64);
impl Fnv {
    fn of(source: &str) -> Self {
        let mut hash = Self(0xcbf2_9ce4_8422_2325);
        hash.feed(source.as_bytes());
        hash
    }
    fn feed(&mut self, bytes: &[u8]) {
        for b in bytes.iter().copied().chain([0xff]) {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Disk(PathBuf);
    impl Disk {
        fn new(name: &str) -> Self {
            let at = std::env::temp_dir().join(format!("photos-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&at);
            fs::create_dir_all(&at).unwrap();
            Self(at)
        }
        fn put(&self, file: &str) -> PathBuf {
            let file = self.0.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, b"x").unwrap();
            file
        }
        fn root(&self, folder: &str, card: bool) -> Root {
            Root {
                source: folder.into(),
                mount: None,
                path: self.0.join(folder),
                card,
            }
        }
    }
    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn listed(roots: &[Root]) -> Vec<(String, bool, Vec<String>)> {
        let albums = list(roots, &AtomicBool::new(false)).unwrap();
        let names = |a: &Album| a.photos.iter().map(|p| p.name.clone()).collect();
        albums
            .iter()
            .map(|a| (a.name.clone(), a.card, names(a)))
            .collect()
    }

    #[test]
    fn each_folder_with_pictures_is_an_album_by_file_name() {
        let disk = Disk::new("albums");
        for file in [
            "own/PHOTOS/b.PNG",
            "own/PHOTOS/Trip/IMG_10.jpg",
            "own/PHOTOS/Trip/img_9.JPG",
            "own/PHOTOS/Trip/notes.txt",
            "own/PHOTOS/Trip/._IMG_9.jpg",
            "own/PHOTOS/.trash/old.jpg",
            "own/PHOTOS/Empty/film.mp4",
            "own/DCIM/100Y2/x.jpg",
            "own/Album/cover.jpg",
            "card/DCIM/100ABCDE/1.heic",
            "card/Photos/Family/a.webp",
            "card/Music/cover.jpg",
        ] {
            disk.put(file);
        }
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let roots = [disk.root("card", true), disk.root("own", false)];
        assert_eq!(
            listed(&roots),
            [
                ("PHOTOS".into(), false, words(&["b.PNG"])),
                ("Trip".into(), false, words(&["img_9.JPG", "IMG_10.jpg"])),
                ("100ABCDE".into(), true, words(&["1.heic"])),
                ("Family".into(), true, words(&["a.webp"])),
            ]
        );
        assert!(any(&roots, &AtomicBool::new(false)));
        assert!(!any(&[disk.root("none", true)], &AtomicBool::new(false)));
    }

    #[test]
    fn a_link_is_not_followed_and_a_deep_or_endless_tree_ends() {
        let disk = Disk::new("links");
        disk.put("own/Photos/a/b/c/d/deep.jpg");
        let secret = disk.put("elsewhere/secret.jpg");
        let photos = disk.0.join("own/Photos");
        std::os::unix::fs::symlink(&photos, photos.join("again")).unwrap();
        std::os::unix::fs::symlink(secret, photos.join("link.jpg")).unwrap();
        assert_eq!(listed(&[disk.root("own", false)]), []);
    }

    #[test]
    fn a_changed_file_has_another_key_and_no_key_tells_a_name() {
        let disk = Disk::new("keys");
        let file = disk.put("own/Photos/Private Party/me.jpg");
        let roots = [disk.root("own", false)];
        let stop = AtomicBool::new(false);
        let before = list(&roots, &stop).unwrap();
        fs::write(&file, b"longer").unwrap();
        let after = list(&roots, &stop).unwrap();
        assert_eq!(before[0].key, after[0].key);
        assert_ne!(before[0].photos[0].key, after[0].photos[0].key);
        assert!(!after[0].key.contains("Party") && after[0].key.len() == 16);
        assert_eq!(after[0].photos[0].key >> 63, 0, "no station's logo");
        assert_eq!(list(&roots, &AtomicBool::new(true)), None, "stopped");
    }
}
