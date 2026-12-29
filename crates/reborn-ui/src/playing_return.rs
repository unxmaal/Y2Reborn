//! Back to Now Playing by itself: a list left alone while music plays gives way to it, as on a
//! classic iPod. It is asked in a pass of the main loop that comes anyway, lit or dark, and wakes
//! nothing; `last_activity` is left as it is, so the screen still goes off when it would.
use crate::Ui;
use reborn_core::{AppModel, PlaybackState, Screen};
use std::time::Duration;

/// The screens it leaves: the lists, Home and Settings' first page. Any other screen stays: one
/// that is read, watched, typed in or set, and an app.
fn leaves(screen: Screen) -> bool {
    use Screen::*;
    matches!(
        screen,
        Home | Music
            | Artists
            | Artist
            | Albums
            | Album
            | Genres
            | Tracks
            | Folders
            | Queue
            | Playlists
            | Playlist
            | Audiobooks
            | Book
            | Videos
            | Search
            | Radio
            | RadioStations
            | RadioCategories
            | Settings
    )
}

impl Ui {
    /// Goes to Now Playing after `idle` without a button press; whether it did.
    pub fn return_to_playing(&mut self, m: &mut AppModel, idle: Duration) -> bool {
        let due = m.settings.playing_return.after().is_some_and(|t| idle >= t);
        if !due || m.playback != PlaybackState::Playing || !leaves(m.screen) {
            return false;
        }
        // Something asks, is typed, is carried or is chosen.
        let busy = m.navigation.modal.is_some()
            || self.keyboard.is_some()
            || self.pairing.is_some()
            || self.alert.is_some()
            || self.update_run
            || crate::photos::one_here(m)
            || self.power_hold.is_some()
            || self.home_moving.is_some()
            || self.playlists.moving.is_some()
            || self.moving().is_some()
            || self.selecting(m).is_some()
            || m.current().is_some_and(reborn_core::Track::is_video);
        if busy {
            return false;
        }
        Self::go(m, Screen::NowPlaying, "");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{app, radios};
    use reborn_core::{Action, Modal, PlayingReturn};

    const MINUTE: Duration = Duration::from_secs(60);

    fn listening(screen: Screen) -> (Ui, AppModel) {
        let mut m = app(screen);
        m.replace_queue(m.library.tracks.clone(), 0).unwrap();
        m.playback = PlaybackState::Playing;
        (radios(), m)
    }

    #[test]
    fn a_list_gives_way_after_a_minute_and_back_returns_to_its_row() {
        let (mut ui, mut m) = listening(Screen::Tracks);
        m.navigation.focus = 3;
        m.navigation.scroll = 1;
        m.navigation.filter = "x".into();
        assert!(!ui.return_to_playing(&mut m, MINUTE - Duration::from_millis(1)));
        assert!(ui.return_to_playing(&mut m, MINUTE));
        assert_eq!(m.screen, Screen::NowPlaying);
        assert!(!ui.return_to_playing(&mut m, MINUTE * 9), "once");
        ui.model_action(&mut m, Action::Back);
        let at = &m.navigation;
        assert_eq!((m.screen, at.focus, at.scroll), (Screen::Tracks, 3, 1));
        assert_eq!(at.filter, "x");
    }

    #[test]
    fn the_setting_says_when_and_off_never() {
        for (setting, seconds) in [
            (PlayingReturn::HalfMinute, 30),
            (PlayingReturn::Minute, 60),
            (PlayingReturn::FiveMinutes, 300),
        ] {
            let (mut ui, mut m) = listening(Screen::Home);
            m.settings.playing_return = setting;
            assert!(!ui.return_to_playing(&mut m, Duration::from_secs(seconds - 1)));
            assert!(ui.return_to_playing(&mut m, Duration::from_secs(seconds)));
        }
        let (mut ui, mut m) = listening(Screen::Home);
        m.settings.playing_return = PlayingReturn::Off;
        assert!(!ui.return_to_playing(&mut m, MINUTE * 600));
    }

    #[test]
    fn only_playing_music_takes_the_screen() {
        for playback in [PlaybackState::Paused, PlaybackState::Stopped] {
            let (mut ui, mut m) = listening(Screen::Albums);
            m.playback = playback;
            assert!(!ui.return_to_playing(&mut m, MINUTE));
        }
    }

    #[test]
    fn what_is_read_set_or_typed_stays() {
        use Screen::*;
        for screen in [
            Lyrics,
            Visualizer,
            WhatsNew,
            TrackInfo,
            Equalizer,
            PcTransfer,
            Update,
            Storage,
            TextEntry,
            Pairing,
            Wifi,
            Bluetooth,
            DateTime,
            Customize,
            SettingsLibrary,
            ErrorReports,
        ] {
            let (mut ui, mut m) = listening(screen);
            assert!(!ui.return_to_playing(&mut m, MINUTE * 9), "{screen:?}");
            assert_eq!(m.screen, screen);
        }
    }

    #[test]
    fn a_question_the_keyboard_or_a_list_being_changed_keeps_the_screen() {
        type Case = (&'static str, fn(&mut Ui, &mut AppModel));
        let cases: [Case; 10] = [
            ("menu", |_, m| m.navigation.modal = Some(Modal::ContextMenu)),
            ("keyboard", |ui, _| {
                let purpose = crate::keyboard::Purpose::LastFmUser;
                ui.keyboard = Some(crate::keyboard::Keyboard::new(purpose, ""));
            }),
            ("pairing", |ui, _| ui.pairing = Some("1234".into())),
            ("alert", |ui, _| ui.alert = Some(crate::Alert::BatteryLow)),
            ("update", |ui, _| ui.update_run = true),
            ("chosen songs", |ui, m| ui.start_selection(m, "track:1")),
            ("a film", |_, m| m.queue[0].codec = "h264/aac".into()),
            ("playlist order", |ui, _| {
                ui.playlists.moving = Some(("a.m3u8".into(), 0, 1));
            }),
            ("home order", |ui, _| {
                ui.home_moving = Some(crate::reorder::Carry { from: 0, to: 1 });
            }),
            ("queue order", |ui, m| ui.start_moving(m.queue_entry_ids[1])),
        ];
        for (what, set) in cases {
            let (mut ui, mut m) = listening(Screen::Playlist);
            set(&mut ui, &mut m);
            assert!(!ui.return_to_playing(&mut m, MINUTE * 9), "{what}");
        }
    }
}
