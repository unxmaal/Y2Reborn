use super::*;
use crate::tests::app;
use reborn_core::{BatterySaver, PlaybackState};

fn album(key: &str, card: bool, count: usize) -> Album {
    let photo = |i: usize| Photo {
        name: format!("IMG_{i:04}.jpg"),
        path: format!("/{key}/IMG_{i:04}.jpg").into(),
        key: i as u64 + if card { 1000 } else { 1 },
    };
    Album {
        key: key.into(),
        name: format!("Album {key}"),
        card,
        photos: (0..count).map(photo).collect(),
    }
}
fn opened() -> (Ui, AppModel) {
    let (mut ui, mut m) = (Ui::default(), app(Screen::Home));
    ui.photos.card = Card::In;
    ui.photos
        .found(vec![album("a", false, 40), album("c", true, 3)]);
    assert!(ui.select_photos(&mut m, PHOTOS));
    (ui, m)
}
fn press(ui: &mut Ui, m: &mut AppModel, action: Action) {
    ui.action(m, &[], action);
}
fn shown(ui: &mut Ui, m: &AppModel) -> u64 {
    let key = ui.photos.at(m).unwrap().key;
    ui.photos.shown = Some(Shown {
        key,
        width: 480,
        height: 320,
    });
    key
}
fn labels(ui: &Ui, m: &AppModel) -> Vec<String> {
    ui.rows(m, &[]).into_iter().map(|r| r.label).collect()
}

#[test]
fn an_album_its_grid_a_photo_and_back_to_the_photo_left() {
    let (mut ui, mut m) = opened();
    assert_eq!(labels(&ui, &m), ["Album a", "Album c"]);
    press(&mut ui, &mut m, Action::Select);
    assert_eq!(
        (m.screen, m.navigation.filter.as_str()),
        (Screen::Videos, "photos:a")
    );
    press(&mut ui, &mut m, Action::WheelClockwise(17));
    assert_eq!((m.navigation.focus, m.navigation.scroll), (17, 5));
    press(&mut ui, &mut m, Action::Select);
    assert_eq!(m.navigation.filter, "photo:a");
    assert_eq!(m.navigation.focus, 17, "the photo that was chosen");
    // A fast wheel is one photo at a time, and the ends are ends.
    press(&mut ui, &mut m, Action::WheelClockwise(6));
    press(&mut ui, &mut m, Action::WheelClockwise(1));
    assert_eq!(m.navigation.focus, 19);
    press(&mut ui, &mut m, Action::Back);
    assert_eq!(m.navigation.filter, "photos:a");
    assert_eq!(m.navigation.focus, 19, "the grid follows");
    press(&mut ui, &mut m, Action::WheelCounterClockwise(99));
    press(&mut ui, &mut m, Action::WheelCounterClockwise(1));
    assert_eq!(m.navigation.focus, 0);
}

#[test]
fn the_visible_page_and_the_next_are_asked_for_and_nothing_else() {
    let (mut ui, mut m) = opened();
    ui.draw(&m, &[], false);
    assert!(ui.photos.drawn(), "the list of albums is read");
    assert_eq!(ui.photos_wanted(&m), Wanted::default());
    press(&mut ui, &mut m, Action::Select);
    ui.photos.failed(3, "broken");
    ui.set_resident_thumbs([1, 2]);
    ui.draw(&m, &[], false);
    let keys: Vec<u64> = ui.photos_wanted(&m).thumbs.iter().map(|t| t.0).collect();
    assert_eq!(keys, (4..=30).collect::<Vec<_>>(), "in order");
    press(&mut ui, &mut m, Action::Select);
    ui.draw(&m, &[], false);
    let wanted = ui.photos_wanted(&m);
    assert_eq!(wanted.photo.map(|p| p.0), Some(1));
    assert_eq!(wanted.next.map(|p| p.0), Some(2));
    assert!(wanted.thumbs.is_empty());
}

#[test]
fn a_drawing_that_is_not_a_photo_page_asks_for_nothing() {
    let (mut ui, mut m) = opened();
    press(&mut ui, &mut m, Action::Select);
    ui.draw(&m, &[], false);
    assert!(ui.photos.drawn() && !ui.photos_wanted(&m).thumbs.is_empty());
    // An app has the screen: the drawing leaves early.
    ui.nothing_moves_until(|| ());
    assert!(!ui.photos.drawn() && ui.photos_wanted(&m).thumbs.is_empty());
    ui.draw(&m, &[], false);
    assert!(ui.photos.drawn(), "the grid goes on");
    m.screen_off = true;
    ui.draw(&m, &[], false);
    assert!(!ui.photos.drawn());
}

#[test]
fn a_card_that_is_out_or_lent_is_named() {
    let (mut ui, mut m) = opened();
    let copy = |ui: &Ui, m: &AppModel| ui.photos.empty_copy(m).0;
    ui.photos.card = Card::Lent;
    ui.photos.card_gone();
    let rows = ui.rows(&m, &[]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].secondary, "With the computer");
    assert!(!rows[1].enabled);
    m.navigation.filter = "photo:c".into();
    assert_eq!(ui.row_count(&m, &[]), 0);
    assert_eq!(copy(&ui, &m), "The Computer Has the SD Card");
    ui.draw(&m, &[], false);
    ui.photos.card = Card::Out;
    assert_eq!(copy(&ui, &m), "The SD Card Is Out");
    ui.photos.card = Card::In;
    assert_eq!(copy(&ui, &m), "This Album Is Gone");
    ui.photos = Photos::default();
    assert_eq!(copy(&ui, &m), "Looking for Photos…");
    ui.photos.found(vec![]);
    m.navigation.filter = PHOTOS.into();
    assert_eq!(copy(&ui, &m), "No Photos Yet");
}

#[test]
fn the_chosen_photo_and_its_frame_stay_inside_the_grid() {
    let (mut ui, mut m) = opened();
    press(&mut ui, &mut m, Action::Select);
    let end = LEFT + COLUMNS as f32 * (CELL + GAP) - GAP;
    for at in [0, 2, 4, 7, 14] {
        m.navigation.focus = at;
        let quads = ui.draw(&m, &[], false);
        let frame: Vec<_> = quads
            .iter()
            .filter(|q| q.color == ui.accent() && q.w == q.h && q.w > CELL)
            .collect();
        assert_eq!(frame.len(), 1, "one closed square at {at}");
        let f = frame[0];
        assert!(f.x >= LEFT && f.x + f.w <= end && f.y >= TOP, "{at}");
    }
}

#[test]
fn home_has_photos_once_there_are_some_and_not_when_taken_off() {
    let mut m = app(Screen::Home);
    let mut ui = Ui::default();
    let there = |ui: &Ui, m: &AppModel| ui.rows(m, &[]).iter().any(|r| r.key == PHOTOS);
    assert!(!there(&ui, &m));
    ui.photos.found(vec![album("c", true, 1)]);
    assert!(there(&ui, &m));
    ui.photos.card_gone();
    assert!(there(&ui, &m), "Photos says where they are");
    m.settings.show_on_home(PHOTOS, false);
    assert!(!there(&ui, &m));
}

fn showing() -> (Ui, AppModel, Instant) {
    let (mut ui, mut m) = opened();
    press(&mut ui, &mut m, Action::Select);
    press(&mut ui, &mut m, Action::Select);
    press(&mut ui, &mut m, Action::Select);
    (ui, m, Instant::now())
}
const SECOND: Duration = Duration::from_secs(1);

#[test]
fn the_slideshow_waits_until_a_photo_is_there_and_starts_over_at_the_end() {
    let (mut ui, mut m, now) = showing();
    m.navigation.focus = 38;
    assert!(ui.photos.slideshow());
    // The storage is slow: the time counts from the picture.
    ui.photos_tick(&mut m, now + SECOND * 60);
    assert_eq!(m.navigation.focus, 38);
    shown(&mut ui, &m);
    ui.photos_tick(&mut m, now + SECOND * 61);
    assert!(!ui.photos_tick(&mut m, now + SECOND * 70));
    assert!(ui.photos_tick(&mut m, now + SECOND * 71));
    assert_eq!(m.navigation.focus, 39);
    // One that cannot be shown is passed over at once.
    let broken = ui.photos.at(&m).unwrap().key;
    ui.photos.failed(broken, "broken");
    assert!(ui.photos_tick(&mut m, now + SECOND * 72));
    assert_eq!(m.navigation.focus, 0);
    let grid = m.navigation.history.last().unwrap();
    assert_eq!(grid.focus, 0, "Back finds the photo");
}

#[test]
fn the_slideshow_ends_after_half_an_hour_without_a_button() {
    let (mut ui, mut m, now) = showing();
    shown(&mut ui, &m);
    ui.photos_tick(&mut m, now + SHOW_LASTS - SECOND * 5);
    assert!(ui.photos.slideshow());
    ui.photos_tick(&mut m, now + SHOW_LASTS + SECOND);
    assert!(!ui.photos.slideshow());
}

#[test]
fn an_album_of_broken_photos_ends_the_slideshow() {
    let (mut ui, mut m, now) = showing();
    for key in 1..=40 {
        ui.photos.failed(key, "broken");
    }
    for _ in 0..=40 {
        ui.photos_tick(&mut m, now);
    }
    assert!(!ui.photos.slideshow());
}

#[test]
fn a_low_battery_and_the_saver_win_over_the_slideshow() {
    type Set = fn(&mut AppModel);
    let cases: [Set; 4] = [
        |m| m.platform.battery.level = LowBattery::Low,
        |m| m.platform.battery.level = LowBattery::Critical,
        |m| m.platform.battery.level = LowBattery::ShuttingDown,
        |m| m.settings.battery_saver = BatterySaver::On,
    ];
    for set in cases {
        let (mut ui, mut m, now) = showing();
        shown(&mut ui, &m);
        assert!(ui.photos.slideshow());
        set(&mut m);
        ui.photos_tick(&mut m, now);
        assert!(!ui.photos.slideshow(), "it does not go on");
        press(&mut ui, &mut m, Action::Select);
        assert!(!ui.photos.slideshow(), "nor starts");
        ui.photo_menu(&mut m, "photo_show");
        assert!(!ui.photos.slideshow(), "from no menu");
    }
}

#[test]
fn leaving_and_the_dark_end_the_slideshow_and_a_question_holds_it() {
    let (mut ui, mut m, now) = showing();
    shown(&mut ui, &m);
    ui.photos_tick(&mut m, now);
    m.navigation.modal = Some(reborn_core::Modal::ContextMenu);
    ui.photos_tick(&mut m, now + SECOND * 50);
    assert_eq!(m.navigation.focus, 0);
    m.navigation.modal = None;
    assert!(!ui.photos_tick(&mut m, now + SECOND * 51));
    m.screen_off = true;
    ui.photos_tick(&mut m, now + SECOND * 52);
    assert!(!ui.photos.slideshow());
    let (mut ui, mut m, now) = showing();
    press(&mut ui, &mut m, Action::Back);
    ui.photos_tick(&mut m, now);
    assert!(!ui.photos.slideshow());
}

#[test]
fn the_menu_starts_an_albums_slideshow_and_sets_its_time() {
    let (mut ui, mut m) = opened();
    m.navigation.focus = 1;
    press(&mut ui, &mut m, Action::ContextMenu);
    let rows = ui.modal_rows_public(&m, &[]);
    assert_eq!(rows[0].label, "Start Slideshow");
    assert_eq!(rows[1].secondary, "10 s");
    for seconds in [20, 5, 10] {
        ui.photo_menu(&mut m, "photo_seconds");
        assert_eq!(m.settings.photo_seconds, seconds);
    }
    assert!(ui.photos.unsaved);
    press(&mut ui, &mut m, Action::Select);
    assert!(ui.photos.slideshow());
    assert_eq!(m.navigation.filter, "photo:c");
    assert_eq!(m.navigation.modal, None);
}

#[test]
fn music_keeps_its_buttons_and_now_playing_takes_a_list_but_no_photo() {
    let (mut ui, mut m, _) = showing();
    let minutes = Duration::from_secs(600);
    m.replace_queue(m.library.tracks.clone(), 0).unwrap();
    m.playback = PlaybackState::Playing;
    assert_eq!(ui.action(&mut m, &[], Action::NextTrack), Effect::NextTrack);
    assert!(
        !ui.return_to_playing(&mut m, minutes),
        "a photo is looked at"
    );
    m.navigation.filter = PHOTOS.into();
    assert!(ui.return_to_playing(&mut m, minutes));
}
