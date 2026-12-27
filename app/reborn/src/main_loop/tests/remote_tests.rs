//! Headphone buttons act on playback, whatever page is open.
use super::*;
use reborn_core::{buttons::Command, lyrics, Action, Effect, PlatformTask};
use reborn_ui::lyrics::{Prepared, State};

const BUTTONS: [Action; 3] = [Action::PlayPause, Action::NextTrack, Action::PreviousTrack];

#[test]
fn next_acts_on_the_button_page() {
    let mut p = Player::new("remote-face", &[20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    p.rt.model.screen = Screen::Customize;
    p.rt.model.navigation.filter = "buttons:now_playing".into();
    p.rt.model.navigation.focus = 0;
    p.rt.remote(Action::NextTrack).unwrap();
    assert_eq!((p.playing(), p.rt.model.navigation.focus), (2, 0));
}

#[test]
fn next_with_nothing_after_the_song_lets_it_play_on() {
    for (name, songs) in [("remote-only", &[20][..]), ("remote-last", &[20, 20])] {
        let last = songs.len() as i64;
        let mut p = Player::new(name, songs, 0, RepeatMode::Off, false);
        p.until(1, 200);
        if last > 1 {
            p.rt.remote(Action::NextTrack).unwrap();
        }
        p.until(last, 200);
        p.rt.remote(Action::NextTrack).unwrap();
        assert_eq!(p.rt.model.playback, PlaybackState::Playing, "{name}");
        p.until(last, 800);
    }
}

#[test]
fn a_bluetooth_press_is_logged_with_its_place_in_the_queue_even_when_it_does_nothing() {
    use avrcp::RemoteAction::{Next, Play};
    let mut p = Player::new("remote-logged", &[20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    for press in [Play, Next, Next] {
        p.rt.remote_button(press).unwrap();
    }
    let events = p.rt.log.events(1000, Some("bluetooth"), None, None);
    let presses: Vec<_> = events
        .iter()
        .filter(|e| e.event == "remote_press")
        .collect();
    let told: Vec<_> = presses
        .iter()
        .map(|e| {
            let f = &e.fields;
            (
                f["button"].as_str(),
                f["acts"].as_bool(),
                f["position"].as_u64(),
            )
        })
        .collect();
    let (play, next) = (Some("Play"), Some("Next"));
    let expected = [
        (play, Some(false), Some(1)),
        (next, Some(true), Some(1)),
        (next, Some(true), Some(2)),
    ];
    assert_eq!(told, expected);
    // As a private report shows it.
    let shown =
        |e: &&reborn_observability::LogEvent| reborn_observability::sanitize(&e.fields, true);
    assert!(presses.iter().map(shown).all(|f| f["songs"] == 2));
}

type Set = fn(&mut Runtime);

#[test]
fn an_update_takes_no_headphone_button() {
    let mut p = Player::new("remote-update", &[20, 20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    p.rt.effect(Effect::NextTrack).unwrap();
    p.until(2, 200);
    let cases: [(&str, Set); 4] = [
        ("update run", |rt| rt.ui.update_run = true),
        ("update", |rt| {
            rt.model.platform.busy = Some(PlatformTask::UpdateApply)
        }),
        ("rollback", |rt| {
            rt.model.platform.busy = Some(PlatformTask::UpdateRollback)
        }),
        ("shutdown", |rt| {
            rt.model.platform.shutting_down = Some(reborn_core::platform::ShutdownIntent {
                id: "test".into(),
                restart: false,
                low_battery: false,
            })
        }),
    ];
    for (name, set) in cases {
        p.rt.ui.update_run = false;
        p.rt.model.platform.busy = None;
        p.rt.model.platform.shutting_down = None;
        set(&mut p.rt);
        for action in BUTTONS {
            let before = (p.rt.model.queue_position, p.rt.model.playback);
            p.rt.remote(action).unwrap();
            let after = (p.rt.model.queue_position, p.rt.model.playback);
            assert_eq!(after, before, "{name}: {action:?}");
        }
    }
}

#[test]
fn next_on_the_lyrics_page_follows_the_song_again() {
    for action in [Action::NextTrack, Action::PreviousTrack] {
        let mut p = Player::new("remote-lyrics", &[20, 20], 0, RepeatMode::Off, false);
        p.until(1, 200);
        let text = (0..20)
            .map(|n| format!("[00:{n:02}]line {n}\n"))
            .collect::<String>();
        let document = lyrics::parse(text.as_bytes()).unwrap();
        let key = lyrics::Key::new(p.rt.model.current().unwrap(), &p.rt.model.sources);
        let prepared = Arc::new(Prepared::new(document));
        p.rt.ui.lyrics.publish(Some(key), State::Ready(prepared));
        p.rt.model.screen = Screen::Lyrics;
        p.rt.ui
            .model_action(&mut p.rt.model, Action::WheelClockwise(1));
        assert!(p.rt.ui.lyrics.browsing());
        p.rt.remote(action).unwrap();
        assert!(!p.rt.ui.lyrics.browsing(), "{action:?}");
    }
}

#[test]
fn a_button_during_a_film_shows_its_controls() {
    let mut p = Player::new("remote-film", &[20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    p.rt.model.queue[0].codec = "h264/aac".into();
    p.rt.model.screen = Screen::NowPlaying;
    for action in BUTTONS {
        p.rt.ui = Ui::default();
        assert!(!p.rt.ui.video_controls_shown());
        // The stand-in film is a sound file: what playback makes of it does not matter here.
        let _ = p.rt.remote(action);
        assert!(p.rt.ui.video_controls_shown(), "{action:?}");
    }
}

#[test]
fn a_button_closes_the_seek_screen() {
    for action in BUTTONS {
        let mut p = Player::new("remote-seek", &[20, 20], 0, RepeatMode::Off, false);
        p.until(1, 200);
        p.rt.model.screen = Screen::NowPlaying;
        p.rt.ui
            .model_action(&mut p.rt.model, Action::Command(Command::Scrub));
        let entry = (p.rt.model.queue_position, p.rt.model.generation);
        let wheel = Action::WheelClockwise(1);
        assert_eq!(p.rt.ui.model_action(&mut p.rt.model, wheel), Effect::None);
        p.rt.remote(action).unwrap();
        // Back on the same entry, a seek screen left behind would take the wheel again.
        (p.rt.model.queue_position, p.rt.model.generation) = entry;
        let effect = p.rt.ui.model_action(&mut p.rt.model, wheel);
        assert!(
            matches!(effect, Effect::AdjustVolume(_)),
            "{action:?}: {effect:?}"
        );
    }
}

#[test]
fn a_marked_moment_is_in_the_log_as_a_report_shows_it_with_the_screen_on_or_dark() {
    let mut p = Player::new("moment", &[20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    p.rt.model.output = AudioOutput::Bluetooth("AA:BB:CC:DD:EE:FF".into());
    for dark in [false, true] {
        p.rt.model.screen_off = dark;
        p.rt.effect(Effect::MarkMoment).unwrap();
        assert_eq!(p.rt.ui.notice, "Moment marked");
    }
    p.rt.model.output = AudioOutput::Wired;
    let events = p.rt.log.events(1000, Some("diagnostics"), None, None);
    let marks: Vec<_> = events
        .iter()
        .filter(|e| e.event == "moment_marked")
        .map(|e| reborn_observability::sanitize(&e.fields, true))
        .collect();
    assert_eq!(marks.len(), 2);
    assert_eq!(
        (&marks[0]["screen_off"], &marks[1]["screen_off"]),
        (&false.into(), &true.into())
    );
    for mark in &marks {
        assert_eq!((&mark["songs"], &mark["position"]), (&2.into(), &1.into()));
        assert_eq!(mark["bluetooth"], true);
        assert!(mark["xruns"].is_number() && mark["load"].is_string());
        let text = mark.to_string();
        assert!(
            !text.contains("AA:BB") && !text.contains("[redacted]"),
            "{text}"
        );
    }
}
