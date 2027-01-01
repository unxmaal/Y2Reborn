//! The pictures of both stores (docs/SKIN-STORE.md, docs/APP-STORE.md): fetched one at a time, checked
//! against the signed list, kept in the cache; and the large one that is on the screen.
use super::skin_store::{answer, replace, thread};
use crate::*;
use reborn_store::{catalog, fetch, Picture};
use std::sync::mpsc::Receiver;

/// Wi-Fi that came back, or a server that was busy: a picture is tried again.
pub(super) const RETRY: Duration = Duration::from_secs(5);

/// Where a store's pictures come from and how they are kept.
pub(super) struct Shelf {
    store: &'static fetch::Store,
    /// How its files in the cache begin.
    prefix: &'static str,
}

pub(super) const SKINS: &Shelf = &Shelf {
    store: &fetch::SKINS,
    prefix: "skin-store-",
};
pub(super) const APPS: &Shelf = &Shelf {
    store: &fetch::APPS,
    prefix: "app-store-",
};
/// Pictures kept of each store, the newest: the first one of every skin, and some of the others.
pub(super) const KEPT: usize = 160;

impl Shelf {
    /// Where a picture of the store lies once it was fetched.
    pub(super) fn file(&self, cache: &Path, picture: &Picture) -> PathBuf {
        let hash = picture.sha256.to_ascii_lowercase();
        cache.join(format!("{}{hash}.webp", self.prefix))
    }

    /// The picture's file in the cache, fetched if it is not there whole.
    pub(super) fn keep(&self, cache: &Path, picture: &Picture) -> Option<PathBuf> {
        let hash = picture.sha256.to_ascii_lowercase();
        let path = self.file(cache, picture);
        let kept = fs::read(&path).is_ok_and(|bytes| reborn_store::sha256(&bytes) == hash);
        if !kept {
            let progress = fetch::Progress::default();
            let limit = catalog::PICTURE_MAX;
            let bytes = fetch::file(self.store, &picture.path, &hash, limit, &progress).ok()?;
            self.forget_old(cache);
            replace(&path, &bytes).ok()?;
        }
        Some(path)
    }

    fn load(&self, cache: &Path, picture: &Picture) -> Option<Pixels> {
        let path = self.keep(cache, picture)?;
        reborn_media::decode_image(&path, 480, 360).ok()
    }

    pub(super) fn forget_old(&self, cache: &Path) {
        let mut kept: Vec<_> = fs::read_dir(cache)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with(self.prefix) && name.ends_with(".webp")
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        kept.sort();
        let extra = kept.len().saturating_sub(KEPT - 1);
        for (_, path) in kept.into_iter().take(extra) {
            let _ = fs::remove_file(path);
        }
    }
}

type Pixels = (u32, u32, Vec<u8>);

/// The large picture a page wants: a skin or an app, and which of its pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wanted {
    Skin(String, usize),
    App(String, usize),
}

#[derive(Default)]
pub(crate) struct LargePicture {
    load: Option<Receiver<(Wanted, Option<Pixels>)>>,
    /// The one that couldn't be had, and when: asked for again after a while (`RETRY`).
    failed: Option<(Wanted, Instant)>,
}

impl LargePicture {
    pub(super) fn loading(&self) -> bool {
        self.load.is_some()
    }
}

impl Runtime {
    fn large_wanted(&self) -> Option<Wanted> {
        let skin = self.ui.store_picture(&self.model);
        let skin = skin.map(|(id, index)| Wanted::Skin(id, index));
        let app = || self.ui.app_picture(&self.model);
        skin.or_else(|| app().map(|(id, index)| Wanted::App(id, index)))
    }

    fn large_shown(&self) -> Option<Wanted> {
        let of = |shown: &Option<(String, usize)>| shown.clone();
        let skin = of(&self.ui.store.picture).map(|(id, index)| Wanted::Skin(id, index));
        let app = of(&self.ui.app_store.picture).map(|(id, index)| Wanted::App(id, index));
        skin.or(app)
    }

    /// Say which picture the renderer holds now; whether there was one before.
    fn show_large(&mut self, now: Option<Wanted>) -> bool {
        let skin = self.ui.store.picture.take().is_some();
        let app = self.ui.app_store.picture.take().is_some();
        match now {
            Some(Wanted::Skin(id, index)) => self.ui.store.picture = Some((id, index)),
            Some(Wanted::App(id, index)) => self.ui.app_store.picture = Some((id, index)),
            None => {}
        }
        skin || app
    }

    /// Fetch the large picture the open page shows, and let go of it after.
    pub(super) fn poll_large_picture(&mut self) {
        // A film's picture is in the same texture.
        let film = self.ui.video.width > 0;
        let wanted = self.large_wanted().filter(|_| !film);
        if let Some(Ok((what, picture))) = answer(&mut self.large_picture.load) {
            let renderer = self
                .graphics
                .as_mut()
                .filter(|_| wanted.as_ref() == Some(&what));
            if let Some(renderer) = renderer {
                let shown = picture.is_some_and(|(w, h, rgba)| renderer.video(&rgba, w, h).is_ok());
                if shown {
                    self.remember_large(&what);
                    self.show_large(Some(what));
                    self.dirty.mark_render();
                } else {
                    self.large_picture.failed = Some((what, Instant::now()));
                }
            }
        }
        let Some(wanted) = wanted else {
            self.large_picture.failed = None;
            if self.show_large(None) && !film {
                if let Some(renderer) = self.graphics.as_mut() {
                    renderer.forget_video();
                }
            }
            return;
        };
        let online = self.ui.online() || self.headless;
        let failed = self.large_picture.failed.as_ref();
        let wait =
            failed.is_some_and(|(what, at)| *what == wanted && (!online || at.elapsed() < RETRY));
        let there = self.large_shown().as_ref() == Some(&wanted);
        if !there && !wait && !self.large_picture.loading() {
            self.large_picture.load = self.load_large(wanted);
        }
    }

    fn load_large(&self, wanted: Wanted) -> Option<Receiver<(Wanted, Option<Pixels>)>> {
        let (shelf, picture) = match &wanted {
            Wanted::Skin(id, index) if *index == reborn_ui::SHIPPED_PICTURE => {
                let small = self.ui.skin_pictures.get(id);
                let file = small.and_then(|small| reborn_platform::skin_pictures::large(small));
                let decode = |file: PathBuf| reborn_media::decode_image(&file, 480, 360).ok();
                return thread(move || (wanted, file.and_then(decode))).ok();
            }
            Wanted::Skin(id, index) => (SKINS, self.skin_store.picture_of(id, *index)?),
            Wanted::App(id, index) => (APPS, self.app_store.picture_of(id, Some(*index))?),
        };
        let (cache, picture) = (self.root.join("cache"), picture.clone());
        thread(move || (wanted, shelf.load(&cache, &picture))).ok()
    }

    /// The picture is in the cache now: a small one can be made from it.
    fn remember_large(&mut self, what: &Wanted) {
        let cache = self.root.join("cache");
        match what {
            Wanted::Skin(id, 0) => {
                if let Some(picture) = self.skin_store.picture_of(id, 0) {
                    let file = SKINS.file(&cache, picture);
                    self.ui.store.files.insert(id.clone(), file);
                }
            }
            Wanted::Skin(..) => {}
            Wanted::App(id, index) => {
                if let Some(picture) = self.app_store.picture_of(id, Some(*index)) {
                    let (path, file) = (picture.path.clone(), APPS.file(&cache, picture));
                    self.ui.app_store.files.insert(path, file);
                }
            }
        }
    }
}
