//! The main loop goes back to Now Playing: when, in the dark too, and without a wake of its own.
use super::*;

fn on_a_list(name: &str, idle: u64) -> Player {
    let mut p = Player::new(name, &[2, 3], 0, RepeatMode::Off, false);
    p.rt.model.playback = PlaybackState::Playing;
    p.rt.model.screen = Screen::Artists;
    p.rt.model.navigation.focus = 1;
    p.rt.last_activity = Instant::now() - Duration::from_secs(idle);
    p.main.periodic = Instant::now() - PERIODIC_EVERY * 2;
    p
}

#[test]
fn a_list_left_alone_gives_way_to_now_playing_lit_or_dark() {
    for dark in [false, true] {
        let mut p = on_a_list("return-due", 61);
        p.rt.model.screen_off = dark;
        let idle_since = p.rt.last_activity;
        p.main.periodic(&mut p.rt);
        assert_eq!(p.rt.model.screen, Screen::NowPlaying, "dark: {dark}");
        assert_eq!(p.rt.model.screen_off, dark, "the screen stays as it was");
        assert_eq!(p.rt.last_activity, idle_since, "nobody pressed a button");
    }
    let mut p = on_a_list("return-early", 50);
    p.main.periodic(&mut p.rt);
    assert_eq!(p.rt.model.screen, Screen::Artists);
}
