//! The bound on places in books: which are forgotten, and what keeps one.
use super::*;
use reborn_core::books::{Progress, EPISODE};
use reborn_core::{MediaSource, Source};

struct Case {
    p: Player,
    card: PathBuf,
}
fn place(path: &Path, heard: u64, finished: bool) -> Progress {
    Progress {
        part_path: path.into(),
        part_name: path.file_name().unwrap().to_string_lossy().into(),
        part_size: heard,
        position_ms: 60_000,
        updated: 0,
        heard,
        finished,
        speed: 1.0,
    }
}
impl Case {
    fn new(name: &str) -> Self {
        let mut p = quiet_player(name);
        let card = p.root.join("card");
        fs::create_dir_all(card.join("Podcasts/Show")).unwrap();
        fs::write(card.join("Podcasts/Show/there.mp3"), b"x").unwrap();
        p.rt.model.sources = vec![Source {
            id: "card-1".into(),
            kind: MediaSource::SdCard("1".into()),
            root: card.clone(),
            online: true,
            mount: "test".into(),
            mount_id: None,
        }];
        p.rt.model.library.scanning = false;
        Case { p, card }
    }
    fn episode(&mut self, source: &str, name: &str, heard: u64, finished: bool) {
        let path = self.card.join("Podcasts/Show").join(name);
        let key = format!("{EPISODE}{source}|{}", path.display());
        let shelf = &mut self.p.rt.model.library.shelf;
        shelf.books.insert(key, place(&path, heard, finished));
    }
    /// The files whose places are left with room for `most`.
    fn left(&mut self, most: usize) -> Vec<String> {
        self.p.rt.trim_shelf(most);
        let books = &self.p.rt.model.library.shelf.books;
        books.values().map(|p| p.part_name.clone()).collect()
    }
}

#[test]
fn only_deleted_finished_episodes_are_forgotten_the_oldest_first() {
    let mut c = Case::new("places-order");
    c.episode("card-1", "a-new.mp3", 9, true);
    c.episode("card-1", "b-old.mp3", 1, true);
    c.episode("card-1", "c-middle.mp3", 2, false);
    c.episode("card-1", "there.mp3", 3, true);
    let book = c.card.join("Audiobooks/Momo/1.mp3");
    let key = format!("card-1|{}", book.display());
    c.p.rt
        .model
        .library
        .shelf
        .books
        .insert(key, place(&book, 4, true));
    assert_eq!(c.left(5).len(), 5, "room for all");
    assert_eq!(
        c.left(4),
        ["1.mp3", "a-new.mp3", "c-middle.mp3", "there.mp3"]
    );
    c.p.rt.listening.shelf_tried = 0;
    assert_eq!(
        c.left(0),
        ["1.mp3", "c-middle.mp3", "there.mp3"],
        "never these"
    );
}

#[test]
fn a_card_that_is_out_or_another_one_forgets_nothing() {
    let mut c = Case::new("places-card");
    c.episode("card-1", "gone.mp3", 1, true);
    c.episode("card-2", "other-card.mp3", 2, true);
    let left = |c: &mut Case| {
        c.p.rt.listening.shelf_tried = 0;
        c.left(0).len()
    };
    c.p.rt.model.sources[0].online = false;
    assert_eq!(left(&mut c), 2, "out");
    c.p.rt.model.sources[0].online = true;
    c.p.rt.model.library.scanning = true;
    assert_eq!(left(&mut c), 2, "being read");
    c.p.rt.model.library.scanning = false;
    // Pulled this moment: still listed, its folder empty.
    let away = c.p.root.join("away");
    fs::rename(&c.card, &away).unwrap();
    assert_eq!(left(&mut c), 2, "no folder");
    fs::create_dir(&c.card).unwrap();
    assert_eq!(left(&mut c), 2, "an empty one");
    fs::remove_dir(&c.card).unwrap();
    fs::rename(&away, &c.card).unwrap();
    assert_eq!(left(&mut c), 1, "the other card's stays");
}

#[test]
fn a_moved_episode_keeps_its_place() {
    let mut c = Case::new("places-moved");
    c.episode("card-1", "moved.mp3", 7, true);
    let mut track = c.p.rt.model.library.tracks[0].clone();
    (track.filename, track.size) = ("moved.mp3".into(), 7);
    c.p.rt.model.library.tracks.push(track);
    assert_eq!(c.left(0).len(), 1);
}

#[test]
fn a_shelf_with_nothing_to_forget_is_not_looked_through_again() {
    let mut c = Case::new("places-once");
    c.episode("card-1", "there.mp3", 1, true);
    assert_eq!(c.left(0).len(), 1);
    fs::remove_file(c.card.join("Podcasts/Show/there.mp3")).unwrap();
    assert_eq!(c.left(0).len(), 1, "not asked again");
    c.episode("card-1", "next.mp3", 2, true);
    assert!(c.left(0).is_empty());
}

#[test]
fn the_bound_holds_when_the_places_are_saved() {
    let mut c = Case::new("places-saved");
    for n in 0..2_005 {
        c.episode("card-1", &format!("{n:04}.mp3"), n + 1, true);
    }
    c.p.rt.write_shelf();
    let saved = crate::books::load_shelf(&c.p.root.join("state/books.json"));
    assert_eq!(saved.books.len(), 2_000);
    assert!(saved.books.keys().all(|k| !k.contains("/0004.mp3")));
}
