//! The pictures in a folder that can be a cover, by their names.
use crate::external_artwork;
use std::{collections::HashSet, path::Path};

const EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// What a folder's cover is called, the likeliest first.
const STEMS: [&str; 7] = [
    "cover", "folder", "front", "album", "albumart", "artwork", "poster",
];

/// The pictures beside a media file, as file names in the order they are tried; one that does not
/// decode falls through to the next. macOS "._*" companions never count.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FolderPictures {
    /// Named like the file (`Film.jpg` beside `Film.mkv`; Kodi's `Film-poster.jpg`, yt-dlp's and
    /// Kodi's `Film-thumb.jpg`).
    pub beside: Vec<String>,
    /// The folder's own: cover, folder, front, album, albumart, artwork, poster (any case, .jpg,
    /// .jpeg, .png, .webp); then Windows Media Player's AlbumArt_{GUID}_Large and AlbumArtSmall;
    /// without any of these the only image in the folder (`<album>.jpg`).
    pub folder: Vec<String>,
}

/// A named cover's place in the order: by name, then by extension.
fn rank(stem: &str, extension: usize) -> Option<usize> {
    if let Some(index) = STEMS.iter().position(|s| *s == stem) {
        return Some(index * EXTENSIONS.len() + extension);
    }
    let base = STEMS.len() * EXTENSIONS.len();
    if stem.starts_with("albumart_{") && stem.ends_with("}_large") {
        return Some(base + extension);
    }
    (stem == "albumartsmall" || (stem.starts_with("albumart_{") && stem.ends_with("}_small")))
        .then_some(base + EXTENSIONS.len() + extension)
}

fn stem(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.to_lowercase()
}

/// The pictures in `folder` for its file `media`. `shared`: the folder holds other things than
/// this file's album (films, podcast episodes, several albums), so its only image does not count
/// when it is named like another of its files.
pub fn folder_pictures(folder: &Path, media: &str, shared: bool) -> Result<FolderPictures, String> {
    let own = stem(media);
    let mut named: Vec<(usize, String)> = Vec::new();
    let mut beside: Vec<(usize, String)> = Vec::new();
    let mut images: Vec<String> = Vec::new();
    let mut files: HashSet<String> = HashSet::new();
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with("._") || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let image = name.rsplit_once('.').and_then(|(_, extension)| {
            let extension = extension.to_ascii_lowercase();
            EXTENSIONS.iter().position(|e| *e == extension)
        });
        let Some(extension) = image else {
            if shared {
                files.insert(stem(name));
            }
            continue;
        };
        let picture = stem(name);
        let suffix = picture.strip_prefix(&own).filter(|_| !own.is_empty());
        if let Some(index) =
            suffix.and_then(|s| ["", "-poster", "-thumb"].iter().position(|x| *x == s))
        {
            beside.push((index * EXTENSIONS.len() + extension, name.to_owned()));
        }
        match rank(&picture, extension) {
            Some(index) => named.push((index, name.to_owned())),
            None => images.push(name.to_owned()),
        }
    }
    named.sort();
    beside.sort();
    let names = |list: Vec<(usize, String)>| list.into_iter().map(|(_, name)| name).collect();
    let mut pictures = FolderPictures {
        beside: names(beside),
        folder: names(named),
    };
    if pictures.folder.is_empty() && images.len() == 1 && !files.contains(&stem(&images[0])) {
        pictures.folder = images;
    }
    Ok(pictures)
}

/// The folder's own pictures (`FolderPictures::folder`), for a folder of one album.
pub fn folder_artwork_candidates(folder: &Path) -> Result<Vec<String>, String> {
    Ok(folder_pictures(folder, "", false)?.folder)
}

pub fn folder_artwork(media: &Path, side: u32) -> Result<Vec<u8>, String> {
    let parent = media.parent().ok_or("media has no parent")?;
    for name in folder_artwork_candidates(parent)? {
        if let Ok(pixels) = external_artwork(&parent.join(name), side) {
            return Ok(pixels);
        }
    }
    Err("no usable folder artwork".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn listed(files: &[&str], media: &str, shared: bool) -> (Vec<String>, Vec<String>) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "reborn-pictures-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        for name in files {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let found = folder_pictures(&root, media, shared).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        (found.beside, found.folder)
    }
    #[test]
    fn a_picture_named_like_the_file_is_its_own() {
        let files = [
            "Film.mkv",
            "film.JPG",
            "Film-poster.png",
            "Film-fanart.jpg",
            "Film 2.jpg",
            "cover.jpg",
        ];
        let (beside, folder) = listed(&files, "Film.mkv", true);
        assert_eq!(beside, ["film.JPG", "Film-poster.png"]);
        assert_eq!(folder, ["cover.jpg"]);
        assert_eq!(listed(&files, "Other.mkv", true).0, [""; 0]);
    }
    #[test]
    fn one_films_poster_is_not_every_films() {
        let files = ["One.mkv", "Two.mkv", "One.jpg"];
        assert_eq!(listed(&files, "Two.mkv", true).1, [""; 0]);
        // In an album's folder the one image is the album's, whatever it is called.
        assert_eq!(listed(&files, "Two.mkv", false).1, ["One.jpg"]);
        // Named like no file here it is the folder's.
        let files = ["One.mkv", "Two.mkv", "Trilogy.jpg"];
        assert_eq!(listed(&files, "Two.mkv", true).1, ["Trilogy.jpg"]);
    }
}
