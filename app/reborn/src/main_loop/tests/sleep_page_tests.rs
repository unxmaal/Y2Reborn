//! Battery > Sleep in the whole player: when the record is read and what holds the player awake.
use super::*;
use reborn_core::platform::{PowerHistory, PowerRun};
use std::cell::Cell;

fn open(p: &mut Player) {
    p.rt.model.screen = Screen::Battery;
    p.rt.model.navigation.filter = reborn_ui::SLEEP.into();
}

#[test]
fn the_record_is_read_once_per_visit() {
    let mut p = Player::new("sleep-page-reads", &[2], 0, RepeatMode::Off, false);
    let reads = Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        PowerHistory {
            current: Some(PowerRun::default()),
            previous: None,
        }
    };
    p.rt.model.screen = Screen::Battery;
    p.rt.fill_sleep_page(read);
    assert_eq!(reads.get(), 0, "Battery itself reads nothing");
    open(&mut p);
    for _ in 0..3 {
        p.rt.fill_sleep_page(read);
    }
    assert_eq!(reads.get(), 1);
    assert!(p.rt.ui.power_history.is_some());
    p.rt.model.screen = Screen::Home;
    p.rt.fill_sleep_page(read);
    assert!(p.rt.ui.power_history.is_none());
    open(&mut p);
    p.rt.fill_sleep_page(read);
    assert_eq!(reads.get(), 2, "a new visit reads again");
    // A night with the page open: the loop's dark pass drops what it showed.
    p.rt.model.screen_off = true;
    p.main.observations(&mut p.rt);
    assert!(p.rt.ui.power_history.is_none());
}

#[test]
fn it_names_what_would_hold_the_player_with_the_screen_off() {
    let mut p = Player::new("sleep-page-reason", &[2], 0, RepeatMode::Off, false);
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    open(&mut p);
    let told = |p: &mut Player| {
        p.rt.fill_sleep_page(PowerHistory::default);
        p.rt.ui.kept_awake_by
    };
    p.rt.model.platform.battery.cable = false;
    p.rt.model.playback = PlaybackState::Stopped;
    assert_eq!(told(&mut p), None, "the lit screen is no answer");
    let timer = reborn_core::stopwatch::Timer::new(5, reborn_platform::scrobble::boottime_ms());
    p.rt.ui.clocks.timer = Some(timer);
    assert_eq!(told(&mut p), Some("timer"));
    p.rt.ui.clocks.timer = None;
    p.rt.model.playback = PlaybackState::Playing;
    assert_eq!(told(&mut p), Some("playing"));
    p.rt.model.platform.battery.cable = true;
    assert_eq!(told(&mut p), Some("charger_hold"));
}
