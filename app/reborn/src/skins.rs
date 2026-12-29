//! Skin packages on disk: finding them and reading their files for the pure
//! compiler in `reborn_ui::skin`. Every file a skin names must resolve (after
//! symbolic links) to a regular file inside its own folder.
use reborn_store::install;
use reborn_ui::skin::{self, Files, Skin, SkinInfo, MANIFEST, MANIFEST_MAX, MAX_SKINS};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// Decodes a picture file: `(path, max_w, max_h) -> (width, height, rgba)`.
pub type Decode<'a> = &'a dyn Fn(&Path, u32, u32) -> Result<(u32, u32, Vec<u8>), String>;

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|_| "is missing".to_owned())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("is not a file".into());
    }
    if meta.len() > limit {
        return Err(format!("is larger than {} KB", limit / 1024));
    }
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err(format!("is larger than {} KB", limit / 1024));
    }
    Ok(out)
}

fn manifest(dir: &Path) -> Result<String, String> {
    let bytes =
        bounded(&dir.join(MANIFEST), MANIFEST_MAX).map_err(|e| format!("{MANIFEST} {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{MANIFEST} is not UTF-8 text"))?;
    // Windows' Notepad may start a file with a byte order mark.
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

/// The skins in the system.
pub const SHIPPED: &str = "/usr/share/reborn/skins";

/// Skins found in `roots`, in name order. A folder name seen in an earlier
/// root hides the same name later (the shipped skins come first).
pub fn scan(roots: &[PathBuf]) -> Vec<SkinInfo> {
    scan_over(roots, Path::new(SHIPPED))
}

/// A skin of the store takes the place of the `shipped` one unless that is newer.
fn updates(dir: &Path, there: &Path, shipped: &Path) -> bool {
    there.starts_with(shipped)
        && install::receipt(dir).is_some_and(|r| r.revision >= install::shipped_revision(there))
}

fn scan_over(roots: &[PathBuf], shipped: &Path) -> Vec<SkinInfo> {
    let mut out: Vec<SkinInfo> = vec![];
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if id.starts_with('.') || !dir.join(MANIFEST).is_file() {
                continue;
            }
            match out.iter().position(|s| s.id == id) {
                Some(at) if updates(&dir, &out[at].dir, shipped) => {
                    out.remove(at);
                }
                Some(_) => continue,
                None if out.len() >= MAX_SKINS => continue,
                None => {}
            }
            let text = manifest(&dir);
            let mut info = skin::describe(&id, dir, text.as_deref().map_err(Clone::clone));
            if !skin::valid_id(&id) {
                info.problem = Some(format!(
                    "Rename its folder \"{id}\": at most 64 letters A to Z, digits, spaces, \
                     dots, - and _"
                ));
            }
            out.push(info);
        }
    }
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

/// A skin folder; `decode` turns a picture file into RGBA.
pub struct Folder<'a> {
    root: PathBuf,
    decode: Decode<'a>,
}

impl Folder<'_> {
    fn resolve(&self, name: &str) -> Result<PathBuf, String> {
        if !skin::relative_name(name) {
            return Err("must be a path inside the skin folder".into());
        }
        let real = self
            .root
            .join(name)
            .canonicalize()
            .map_err(|_| "is missing".to_owned())?;
        if !real.starts_with(&self.root) || !real.is_file() {
            return Err("must be a file inside the skin folder".into());
        }
        Ok(real)
    }
}

impl Files for Folder<'_> {
    fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>, String> {
        bounded(&self.resolve(name)?, limit)
    }
    fn picture(&self, name: &str, max_w: u32, max_h: u32) -> Result<(u32, u32, Vec<u8>), String> {
        let path = self.resolve(name)?;
        bounded(&path, 16 * 1024 * 1024)?;
        (self.decode)(&path, max_w, max_h)
    }
}

/// Read and compile the skin in `dir` (folder name `id`).
pub fn load(dir: &Path, id: &str, decode: Decode) -> Result<Skin, String> {
    let root = dir
        .canonicalize()
        .map_err(|e| format!("the skin folder cannot be read ({e})"))?;
    let text = manifest(&root)?;
    skin::compile(id, &text, &Folder { root, decode })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_skin_stands_for_the_shipped_one_unless_that_is_newer() {
        let t = temp("override");
        let (shipped, mine) = (t.0.join("system"), t.0.join("Skins"));
        let put = |root: &Path, name: &str, note: &str, revision: u32| {
            let dir = root.join("neon");
            fs::create_dir_all(&dir).unwrap();
            let text = format!(r#"{{"format": 1, "name": "{name}"}}"#);
            fs::write(dir.join(MANIFEST), text).unwrap();
            let text = format!(r#"{{"id": "neon", "revision": {revision}}}"#);
            fs::write(dir.join(note), text).unwrap();
        };
        let roots = [shipped.clone(), mine.clone()];
        let shown = || scan_over(&roots, &shipped)[0].name.clone();
        put(&shipped, "Shipped", "listing.json", 2);
        put(&mine, "Mine", "notes.txt", 9);
        assert_eq!(shown(), "Shipped", "a copy by hand stays hidden, as ever");
        put(&mine, "Mine", "store.json", 2);
        assert_eq!(shown(), "Mine");
        put(&shipped, "Shipped", "listing.json", 3);
        assert_eq!(shown(), "Shipped");
    }

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("reborn-skins-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    /// Test pictures are text files holding "WxH".
    fn decode(path: &Path, max_w: u32, max_h: u32) -> Result<(u32, u32, Vec<u8>), String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let (w, h) = text.trim().split_once('x').ok_or("not a test picture")?;
        let (w, h): (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
        if w > max_w || h > max_h {
            return Err("too large".into());
        }
        Ok((w, h, [255, 0, 0, 255].repeat((w * h) as usize)))
    }
    fn write(dir: &Path, name: &str, format: u32, image: &str) {
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/bar.png"), "8x30").unwrap();
        fs::write(
            dir.join(MANIFEST),
            serde_json::json!({"format": format, "name": name, "author": "Tester",
                "palette": {"bg": "#FFFFFF", "text": "#000000"},
                "images": {"bar": image},
                "screens": {"toast": [{"type": "image", "w": 10, "h": 10, "image": "bar"}]}})
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn scan_lists_skins_by_name_with_problems_and_the_first_root_wins() {
        let (a, b) = (temp("scan-a"), temp("scan-b"));
        write(&a.0.join("classic"), "Test", 1, "images/bar.png");
        write(&b.0.join("classic"), "Other", 1, "images/bar.png");
        write(&b.0.join("Neon"), "Neon Nights", 9, "images/bar.png");
        fs::create_dir_all(b.0.join("not-a-skin")).unwrap();
        fs::create_dir_all(b.0.join(".hidden")).unwrap();
        fs::write(b.0.join(".hidden").join(MANIFEST), "{}").unwrap();
        let found = scan(&[a.0.clone(), b.0.clone(), PathBuf::from("/nonexistent")]);
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["Neon", "classic"]);
        assert!(found[1].dir.starts_with(&a.0));
        assert_eq!(found[1].author, "Tester");
        assert!(found[0].problem.as_deref().unwrap().contains("format 9"));
    }

    #[test]
    fn every_shipped_skin_loads_cleanly_with_clock_keyboard_and_live_radio() {
        // Pictures by their PNG header size; the layouts are what is checked.
        let png = |path: &Path, _: u32, _: u32| -> Result<(u32, u32, Vec<u8>), String> {
            let b = fs::read(path).map_err(|e| e.to_string())?;
            let dim = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
            let (w, h) = (dim(16), dim(20));
            Ok((w, h, [0, 0, 0, 255].repeat((w * h) as usize)))
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins");
        let found = scan(&[root]);
        assert_eq!(found.len(), 23);
        for info in found {
            let skin = load(&info.dir, &info.id, &png).unwrap();
            assert!(skin.warnings.is_empty(), "{}: {:?}", info.id, skin.warnings);
            let text = manifest(&info.dir).unwrap();
            assert!(text.contains("{clock}"), "{} has no clock", info.id);
            // Today's screens: its own keyboard header, and a station is live.
            assert!(
                skin.layout_names().contains(&"keyboard"),
                "{} keyboard",
                info.id
            );
            assert!(
                text.contains("live") || !text.contains("{queue_index}"),
                "{} shows a queue position for a station",
                info.id
            );
        }
    }

    #[test]
    fn the_guides_example_skins_load_cleanly() {
        // docs/skins.md tells skin makers to start from these; they must load as they are.
        let png = |path: &Path, _: u32, _: u32| -> Result<(u32, u32, Vec<u8>), String> {
            let b = fs::read(path).map_err(|e| e.to_string())?;
            let dim = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
            let (w, h) = (dim(16), dim(20));
            Ok((w, h, [0, 0, 0, 255].repeat((w * h) as usize)))
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/skin-example");
        let found = scan(&[root]);
        let mut names: Vec<_> = found.iter().map(|info| info.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Console", "Ember", "Poster"]);
        for info in found {
            let skin = load(&info.dir, &info.id, &png).unwrap();
            assert!(skin.warnings.is_empty(), "{}: {:?}", info.id, skin.warnings);
        }
    }

    #[test]
    fn files_stay_inside_the_skin_folder() {
        let t = temp("paths");
        let dir = t.0.join("s");
        write(&dir, "S", 1, "images/bar.png");
        assert!(load(&dir, "s", &decode).is_ok());
        for (file, needle) in [
            ("../outside.png", "must be a path inside"),
            ("/etc/hostname", "must be a path inside"),
            ("images/missing.png", "is missing"),
        ] {
            write(&dir, "S", 1, file);
            let error = load(&dir, "s", &decode).unwrap_err();
            assert!(error.contains(needle), "{file}: {error}");
        }
        fs::write(t.0.join("outside.png"), "8x8").unwrap();
        write(&dir, "S", 1, "images/link.png");
        std::os::unix::fs::symlink(t.0.join("outside.png"), dir.join("images/link.png")).unwrap();
        let error = load(&dir, "s", &decode).unwrap_err();
        assert!(error.contains("inside the skin folder"), "{error}");
        // An oversized manifest is refused before it is parsed.
        fs::write(dir.join(MANIFEST), vec![b' '; MANIFEST_MAX as usize + 1]).unwrap();
        assert!(load(&dir, "s", &decode).unwrap_err().contains("larger"));
    }

    #[test]
    fn a_manifest_saved_by_windows_notepad_loads() {
        let root = temp("bom");
        let dir = root.0.join("Mine");
        write(&dir, "Mine", 1, "images/bar.png");
        let file = dir.join(MANIFEST);
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("\u{feff}{text}")).unwrap();
        assert_eq!(scan(std::slice::from_ref(&root.0))[0].problem, None);
        assert!(load(&dir, "Mine", &decode).is_ok());
    }
    #[test]
    fn a_skin_folder_with_a_name_that_cannot_be_used_says_so() {
        for name in ["Ember (1)", "Fr\u{fc}hling", "Eric's", &"long".repeat(17)] {
            let root = temp("name");
            write(&root.0.join(name), "Mine", 1, "images/bar.png");
            let found = scan(std::slice::from_ref(&root.0));
            assert_eq!(found.len(), 1, "\"{name}\" is left out without a word");
            let problem = found[0].problem.as_deref().unwrap_or_default();
            assert!(
                problem.starts_with("Rename its folder"),
                "{name}: {problem}"
            );
        }
    }
    #[test]
    fn every_shipped_and_example_skin_draws_the_menus_itself() {
        use reborn_core::{AppModel, Screen};
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let found = scan(&[base.join("skins"), base.join("docs/skin-example")]);
        assert_eq!(found.len(), 26);
        for info in found {
            let skin = load(&info.dir, &info.id, &|f, w, h| {
                reborn_media::decode_image(f, w, h)
            })
            .unwrap();
            let mut ui = reborn_ui::Ui::default();
            ui.skin = Some(std::rc::Rc::new(skin));
            for screen in [
                Screen::Home,
                Screen::Settings,
                Screen::SettingsDisplay,
                Screen::Theme,
            ] {
                let m = AppModel {
                    screen,
                    ..Default::default()
                };
                let layout = ui.skin_layout_name(&m, &[]);
                assert!(layout.is_some(), "{}: {screen:?}", info.id);
            }
        }
    }

    /// y2r-vs1f: the page of a book or an episode shows more than its buttons.
    #[test]
    fn every_skin_shows_a_books_title_author_and_length() {
        use reborn_core::{books, AppModel, Screen, Track};
        let track = |path: &str, title: &str, author: &str, ms| {
            let mut t = Track {
                id: 1,
                path: path.into(),
                filename: path.rsplit('/').next().unwrap().into(),
                title: title.into(),
                album: title.into(),
                artist: author.into(),
                album_artist: author.into(),
                duration_ms: ms,
                online: true,
                ..Default::default()
            };
            t.book = books::is_book(&t);
            t
        };
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for info in scan(&[base.join("skins"), base.join("docs/skin-example")]) {
            let decode = |f: &Path, w, h| reborn_media::decode_image(f, w, h);
            let skin = std::rc::Rc::new(load(&info.dir, &info.id, &decode).unwrap());
            let drawn = |t: Track| {
                // A new one each time: it keeps what it read of a library.
                let mut ui = reborn_ui::Ui::default();
                ui.skin = Some(skin.clone());
                let tracks = [t];
                let mut m = AppModel {
                    screen: Screen::Book,
                    ..Default::default()
                };
                m.navigation.filter = books::books(&tracks)[0].key.clone();
                ui.draw(&m, &tracks, false);
                format!("{:?}", ui.draw(&m, &tracks, false))
            };
            let (book, show) = ("/m/Audiobooks/x/1.mp3", "/m/Podcasts/Aaaa/1.mp3");
            let is = drawn(track(book, "Momo", "Ende", 60_000));
            let id = &info.id;
            assert_eq!(is, drawn(track(book, "Momo", "Ende", 60_000)), "{id}");
            assert_ne!(
                is,
                drawn(track(book, "Nono", "Ende", 60_000)),
                "{id}: title"
            );
            assert_ne!(
                is,
                drawn(track(book, "Momo", "Bode", 60_000)),
                "{id}: author"
            );
            assert_ne!(
                is,
                drawn(track(book, "Momo", "Ende", 540_000)),
                "{id}: length"
            );
            let is = drawn(track(show, "Momo", "", 60_000));
            assert_ne!(is, drawn(track(show, "Nono", "", 60_000)), "{id}: episode");
            assert_ne!(
                is,
                drawn(track(show, "Momo", "", 540_000)),
                "{id}: its length"
            );
            let other = show.replace("Aaaa", "Bbbb");
            assert_ne!(
                is,
                drawn(track(&other, "Momo", "", 60_000)),
                "{id}: its show"
            );
        }
    }
}
