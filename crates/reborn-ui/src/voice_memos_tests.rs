use super::*;
use MemoRequest::*;

fn page(memos: usize) -> (Ui, AppModel) {
    let mut ui = Ui::default();
    let memo = |i: usize| Memo {
        name: format!("Memo {i}"),
        ..Memo::default()
    };
    ui.memos.list = (0..memos).map(memo).collect();
    let m = AppModel {
        screen: Screen::VoiceMemos,
        ..AppModel::default()
    };
    (ui, m)
}
fn recording(paused: bool) -> State {
    State::Recording {
        ms: 1000,
        levels: vec![0.5],
        paused,
    }
}
fn playing(memo: usize) -> State {
    State::Playing {
        memo,
        ms: 1000,
        levels: vec![],
        paused: false,
    }
}
fn asks(request: MemoRequest) -> Option<Effect> {
    Some(Effect::Memo(request))
}

#[test]
fn only_the_button_on_the_lit_page_starts_a_recording() {
    let (mut ui, mut m) = page(2);
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Record));
    for action in [Action::PlayPause, Action::ContextMenu, Action::NextTrack] {
        assert_ne!(ui.memos_action(&m, action), asks(Record));
    }
    m.screen_off = true;
    assert_eq!(ui.memos_action(&m, Action::Select), None);
    m.screen_off = false;
    ui.locked = true;
    assert_eq!(ui.memos_action(&m, Action::Select), None);
    ui.locked = false;
    m.screen = Screen::Home;
    assert_eq!(ui.memos_action(&m, Action::Select), None);
}

#[test]
fn the_wheel_stays_in_the_list_and_select_plays() {
    let (mut ui, m) = page(2);
    let _ = ui.memos_action(&m, Action::WheelCounterClockwise(3));
    assert_eq!(ui.memos.focus, 0);
    let _ = ui.memos_action(&m, Action::WheelClockwise(1));
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Play(0)));
    let _ = ui.memos_action(&m, Action::WheelClockwise(200));
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Play(1)));
    assert_eq!(ui.memos_action(&m, Action::Back), None, "as everywhere");
}

#[test]
fn a_recording_ends_only_by_its_button_by_back_or_by_home() {
    let (mut ui, m) = page(1);
    ui.memos.state = recording(false);
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Pause));
    assert_eq!(ui.memos_action(&m, Action::PlayPause), asks(Pause));
    let _ = ui.memos_action(&m, Action::WheelClockwise(1));
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Stop));
    assert_eq!(ui.memos_action(&m, Action::Back), asks(Stop));
    assert_eq!(ui.memos_action(&m, Action::Home), None);
    // Nothing else leaves the page or moves the music.
    for action in [
        Action::ShowNowPlaying,
        Action::NextTrack,
        Action::PreviousTrack,
        Action::ContextMenu,
        Action::Command(reborn_core::buttons::Command::Queue),
    ] {
        assert_eq!(
            ui.memos_action(&m, action),
            Some(Effect::None),
            "{action:?}"
        );
    }
    for action in [Action::VolumeUp, Action::PowerShort, Action::PowerHold] {
        assert_eq!(ui.memos_action(&m, action), None, "{action:?}");
    }
}

#[test]
fn a_memo_is_deleted_only_after_the_question() {
    let (mut ui, m) = page(3);
    ui.memos.focus = 2;
    assert_eq!(ui.memos_action(&m, Action::ContextMenu), Some(Effect::None));
    assert_eq!(ui.memos.state, State::Delete { memo: 1 });
    // Keep stands first.
    assert_eq!(ui.memos_action(&m, Action::Select), Some(Effect::None));
    assert_eq!((&ui.memos.state, ui.memos.focus), (&State::List, 2));
    let _ = ui.memos_action(&m, Action::ContextMenu);
    assert_eq!(ui.memos_action(&m, Action::Back), Some(Effect::None));
    ui.memos.state = playing(1);
    ui.memos.focus = 1;
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Stop));
    assert_eq!(ui.memos.state, State::Delete { memo: 1 });
    let _ = ui.memos_action(&m, Action::WheelClockwise(1));
    assert_eq!(ui.memos_action(&m, Action::Select), asks(Delete(1)));
    assert_eq!(ui.memos.state, State::List);
    // One came above it.
    ui.memos.state = State::Delete { memo: 1 };
    ui.memos.follow(|row| row + 1);
    assert_eq!(ui.memos.state, State::Delete { memo: 2 });
    // The memo went while it was asked for.
    ui.memos.state = State::Delete { memo: 2 };
    ui.memos.list.pop();
    ui.memos.settle();
    assert_eq!(ui.memos.state, State::List);
}

#[test]
fn previous_and_next_move_in_a_memo() {
    let (mut ui, m) = page(1);
    ui.memos.state = playing(0);
    assert_eq!(ui.memos_action(&m, Action::NextTrack), asks(Skip(1)));
    assert_eq!(ui.memos_action(&m, Action::SeekBackward), asks(Skip(-1)));
    assert_eq!(ui.memos_action(&m, Action::Back), asks(Stop));
}

#[test]
fn home_shows_it_only_with_a_microphone_and_it_can_be_hidden() {
    let ui = Ui::default();
    let mut m = AppModel::default();
    let shown = |ui: &Ui, m: &AppModel| {
        let shelves = ui.home_shelves(m, &[]);
        m.settings.home_place_shown("voice_memos", shelves)
    };
    let offered = |ui: &Ui, m: &AppModel| {
        let places = ui.home_menu_places(m);
        places.iter().any(|(key, _)| *key == "voice_memos")
    };
    assert!(!shown(&ui, &m) && !offered(&ui, &m));
    m.microphone = true;
    assert!(shown(&ui, &m) && offered(&ui, &m));
    m.settings.show_on_home("voice_memos", false);
    assert!(!shown(&ui, &m));
}

#[test]
fn the_lock_page_says_that_a_recording_goes_on() {
    let (mut ui, m) = page(0);
    let quads = |ui: &Ui| {
        let mut c = Canvas::default();
        crate::lock_page::draw(&mut c, ui, &m);
        c.draw.len()
    };
    let without = quads(&ui);
    ui.memos.state = recording(false);
    assert!(quads(&ui) > without);
}
