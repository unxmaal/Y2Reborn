use super::*;
use crate::main_loop::tests::Player;
use reborn_core::{
    platform::LowBattery, Action, MediaSource, PlatformTask, RepeatMode, Screen, Source,
};
use std::sync::atomic::AtomicUsize;

/// A helper in name: how many live, and what they read.
#[derive(Default)]
struct Helpers {
    alive: AtomicUsize,
    started: AtomicUsize,
    small: AtomicUsize,
    /// Small ones it may still make; then it waits to be stopped.
    allowed: AtomicUsize,
    /// Hears no stop, as a read of a dying card.
    deaf: AtomicBool,
}
struct Fake(Arc<Helpers>);
impl Drop for Fake {
    fn drop(&mut self) {
        self.0.alive.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Reader for Fake {
    fn read(&mut self, _: &Path, size: PhotoSize, stop: &AtomicBool) -> Result<Photo, PhotoError> {
        let (width, height) = match size {
            PhotoSize::Within(w, h) => (u32::from(w), u32::from(h)),
            PhotoSize::Square(n) => (u32::from(n), u32::from(n)),
        };
        if matches!(size, PhotoSize::Square(_)) {
            while self.0.small.load(Ordering::SeqCst) >= self.0.allowed.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) && !self.0.deaf.load(Ordering::SeqCst) {
                    return Err(PhotoError::Stopped);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            self.0.small.fetch_add(1, Ordering::SeqCst);
        }
        Ok(Photo {
            width,
            height,
            rgba: vec![128; (width * height * 4) as usize],
        })
    }
}

fn plenty(_: &Path) -> Option<u64> {
    Some(STAYS_FREE * 2)
}
fn little(_: &Path) -> Option<u64> {
    Some(STAYS_FREE - 1)
}
fn player(name: &str, photos: usize, allowed: usize) -> (Player, Arc<Helpers>) {
    let mut p = Player::new(name, &[2], 0, RepeatMode::Off, false);
    let folder = p.root.join("disk/Photos/Secret Party");
    fs::create_dir_all(&folder).unwrap();
    for i in 0..photos {
        fs::write(folder.join(format!("me-{i}.jpg")), b"x").unwrap();
    }
    p.rt.model.sources = vec![Source {
        id: "internal".into(),
        kind: MediaSource::Internal,
        root: p.root.join("disk"),
        online: true,
        mount: String::new(),
        mount_id: None,
    }];
    let helpers = Arc::new(Helpers::default());
    helpers.allowed.store(allowed, Ordering::SeqCst);
    let made = helpers.clone();
    STATE.with_borrow_mut(|s| {
        *s = State::default();
        s.free = plenty;
        s.make = Arc::new(move || {
            made.alive.fetch_add(1, Ordering::SeqCst);
            made.started.fetch_add(1, Ordering::SeqCst);
            Box::new(Fake(made.clone()))
        });
    });
    (p, helpers)
}
/// Passes of the main loop until `done`.
fn until(p: &mut Player, what: &str, done: impl Fn(&mut Player) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(p) {
        assert!(Instant::now() < end, "{what}");
        p.rt.photos_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn draw(p: &mut Player) {
    p.rt.ui.draw(&p.rt.model, &[], false);
}
fn press(p: &mut Player, action: Action) {
    p.rt.ui.action(&mut p.rt.model, &[], action);
    draw(p);
}
/// The first album's grid.
fn grid(p: &mut Player) {
    p.rt.model.screen = Screen::Videos;
    p.rt.model.navigation.filter = reborn_ui::photos::PHOTOS.into();
    draw(p);
    until(p, "the albums", |p| p.rt.ui.photos.listed());
    press(p, Action::Select);
}
fn small(h: &Arc<Helpers>) -> usize {
    h.small.load(Ordering::SeqCst)
}
fn alive(h: &Arc<Helpers>) -> usize {
    h.alive.load(Ordering::SeqCst)
}

#[test]
fn an_app_ends_the_helper_and_the_grid_goes_on_after_it() {
    let (mut p, h) = player("photos-app", 40, 7);
    grid(&mut p);
    until(&mut p, "half a grid", |_| small(&h) == 7);
    assert_eq!(alive(&h), 1);
    // An app's frame leaves the drawing early.
    p.rt.ui.no_page_drawn();
    until(&mut p, "the helper goes", |_| alive(&h) == 0);
    h.allowed.store(100, Ordering::SeqCst);
    for _ in 0..20 {
        p.rt.photos_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!((small(&h), alive(&h)), (7, 0), "no work beside the app");
    assert!(!coming());
    draw(&mut p);
    until(&mut p, "the grid goes on", |_| small(&h) >= 30);
    // Those from before came from the storage.
    until(&mut p, "it is quiet then", |_| !coming());
    assert_eq!((small(&h), h.started.load(Ordering::SeqCst)), (30, 2));
}

/// Asks for the task as the menu does; no platform answers here, so it fails afterwards.
fn ask(p: &mut Player, task: PlatformTask) {
    assert!(p.rt.on_platform(task).is_err());
}

#[test]
fn a_card_that_is_asked_for_is_let_go_before_the_platform_hears_of_it() {
    for task in [PlatformTask::SdRepair, PlatformTask::SdDisk(true)] {
        let (mut p, h) = player("photos-leave-card", 40, 7);
        p.rt.model.sources[0].kind = MediaSource::SdCard("card".into());
        grid(&mut p);
        until(&mut p, "half a grid", |_| small(&h) == 7);
        ask(&mut p, task);
        assert_eq!(alive(&h), 0, "{task:?}: nothing holds a file");
        STATE.with_borrow(|s| assert!(s.looking.is_none()));
        // While the platform is at it, nothing opens the card again.
        p.rt.model.platform.busy = Some(task);
        h.allowed.store(100, Ordering::SeqCst);
        for _ in 0..20 {
            p.rt.photos_tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!((small(&h), alive(&h)), (7, 0));
        p.rt.model.platform.busy = None;
        until(&mut p, "it goes on", |_| small(&h) >= 30);
    }
}

#[test]
fn a_dying_card_does_not_hold_the_player_when_it_is_asked_for() {
    let (mut p, h) = player("photos-deaf", 5, 1);
    h.deaf.store(true, Ordering::SeqCst);
    grid(&mut p);
    until(&mut p, "one is read", |_| small(&h) == 1);
    let asked = Instant::now();
    ask(&mut p, PlatformTask::SdRepair);
    assert!(asked.elapsed() < LET_GO * 3, "{:?}", asked.elapsed());
    h.allowed.store(100, Ordering::SeqCst);
}

#[test]
fn a_computer_that_takes_the_card_ends_work_on_it_without_a_new_scan() {
    let (mut p, h) = player("photos-lent", 40, 7);
    p.rt.model.sources[0].kind = MediaSource::SdCard("card".into());
    grid(&mut p);
    until(&mut p, "half a grid", |_| small(&h) == 7);
    // The list of volumes still has the card, and a scan runs.
    p.rt.model.library.scanning = true;
    STATE.with_borrow_mut(|s| s.lent = || true);
    until(&mut p, "said", |p| p.rt.ui.photos.card == Card::Lent);
    until(&mut p, "its reader is gone", |_| {
        !coming() && alive(&h) < h.started.load(Ordering::SeqCst)
    });
    h.allowed.store(100, Ordering::SeqCst);
    for _ in 0..20 {
        p.rt.photos_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(small(&h), 7, "nothing more from the card");
    STATE.with_borrow_mut(|s| s.lent = || false);
    until(&mut p, "it is back", |p| p.rt.ui.photos.card == Card::In);
}

#[test]
fn another_page_the_dark_and_sleep_end_the_helper() {
    let leave: [fn(&mut Player); 3] = [
        |p| p.rt.model.screen = Screen::Albums,
        |p| p.rt.model.screen_off = true,
        |p| p.rt.sleep_prepared = true,
    ];
    for (i, leave) in leave.into_iter().enumerate() {
        let (mut p, h) = player(&format!("photos-leave-{i}"), 3, 100);
        grid(&mut p);
        press(&mut p, Action::Select);
        until(&mut p, "the photo", |p| p.rt.ui.photos.shown.is_some());
        assert_eq!(alive(&h), 1);
        leave(&mut p);
        draw(&mut p);
        until(&mut p, "the helper goes", |_| alive(&h) == 0);
        assert_eq!(p.rt.ui.photos.shown, None, "case {i}");
    }
}

#[test]
fn small_pictures_are_the_first_to_go_when_storage_is_short() {
    let (mut p, h) = player("photos-storage", 5, 100);
    let kept = p.root.join("cache").join(FOLDER);
    let count = |f: &Path| fs::read_dir(f).map_or(0, |d| d.count());
    grid(&mut p);
    until(&mut p, "all are kept", |_| count(&kept) == 5 && !coming());
    STATE.with_borrow_mut(|s| (s.free, s.storage) = (little, None));
    until(&mut p, "they go", |_| !kept.exists());
    p.rt.ui.no_page_drawn();
    until(&mut p, "the helper goes", |_| alive(&h) == 0);
    draw(&mut p);
    until(&mut p, "made again", |_| small(&h) == 10 && !coming());
    assert!(!kept.exists(), "and not kept");
}

#[test]
fn clear_cache_takes_them_and_the_oldest_give_way() {
    let (p, _) = player("photos-clear", 0, 0);
    let cache = p.root.join("cache");
    let mut kept = Kept {
        folder: cache.join(FOLDER),
        count: Some(KEPT),
        free: plenty,
    };
    let picture = vec![90; THUMB_SIZE * THUMB_SIZE * 4];
    kept.store(1, &picture);
    assert_eq!(kept.count, Some(1), "counted again once it seems full");
    assert!(kept.load(1).is_some() && kept.load(2).is_none());
    crate::clear_cache(&cache).unwrap();
    assert!(kept.load(1).is_none());
}

#[test]
fn a_slideshow_holds_the_screen_on_and_a_low_battery_ends_that() {
    let (mut p, _) = player("photos-show", 3, 100);
    grid(&mut p);
    press(&mut p, Action::Select);
    press(&mut p, Action::Select);
    assert!(p.rt.ui.photos.slideshow());
    let before = Instant::now() - Duration::from_secs(50);
    p.rt.last_activity = before;
    p.rt.photos_tick();
    assert!(p.rt.last_activity > before);
    p.rt.model.platform.battery.level = LowBattery::Low;
    p.rt.last_activity = before;
    p.rt.photos_tick();
    assert!(!p.rt.ui.photos.slideshow());
    assert_eq!(p.rt.last_activity, before);
}

#[test]
fn home_gets_photos_and_a_card_taken_out_is_said() {
    let (mut p, _) = player("photos-home", 1, 100);
    p.rt.model.sources[0].kind = MediaSource::SdCard("card".into());
    let place = |p: &Player| {
        let rows = p.rt.ui.rows(&p.rt.model, &[]);
        rows[p.rt.model.navigation.focus].key.clone()
    };
    p.rt.model.navigation.focus = 3;
    let before = place(&p);
    until(&mut p, "found", |p| p.rt.ui.photos.any);
    assert_eq!(place(&p), before, "the chosen row stays chosen");
    grid(&mut p);
    assert_eq!(p.rt.ui.photos.card, Card::In);
    p.rt.model.sources.clear();
    until(&mut p, "out", |p| p.rt.ui.photos.card == Card::Out);
    until(&mut p, "nothing hangs", |_| !coming());
    draw(&mut p);
}

#[test]
fn the_log_has_no_name_and_no_place() {
    let (mut p, h) = player("photos-log", 3, 100);
    grid(&mut p);
    until(&mut p, "read", |_| small(&h) == 3 && !coming());
    p.rt.ui.no_page_drawn();
    until(&mut p, "ended", |_| alive(&h) == 0);
    let logs = p.root.join("logs");
    until(&mut p, "logged", |_| {
        read_all(&logs).contains("reader_ended")
    });
    let text = read_all(&logs);
    assert!(!text.contains("Secret") && !text.contains("me-0"), "{text}");
}
fn read_all(folder: &Path) -> String {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files
        .filter_map(|f| fs::read_to_string(f.path()).ok())
        .collect()
}
