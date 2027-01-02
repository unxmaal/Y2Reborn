use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    root: PathBuf,
    track: Track,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "reborn-lyrics-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("Original.mp3");
        fs::write(&path, b"local media fixture").unwrap();
        let meta = fs::metadata(&path).unwrap();
        let modified = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64;
        let track = Track {
            id: 1,
            source_id: "internal".into(),
            path,
            online: true,
            size: meta.len(),
            mtime: modified,
            ..Track::default()
        };
        Self { root, track }
    }
    fn model(&self) -> AppModel {
        let mut model = AppModel {
            screen: Screen::Lyrics,
            ..AppModel::default()
        };
        model.settings.music_directory = self.root.clone();
        model.queue = vec![self.track.clone()];
        model
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn wait(controller: &mut Controller, model: &AppModel, view: &mut reborn_ui::lyrics::View) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        controller.tick(model, view);
        if !matches!(view.state, State::Loading) {
            return;
        }
        assert!(Instant::now() < deadline, "lyrics worker did not finish");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn actual_sidecar_load_is_cached_tracks_the_audio_position_and_quiesces() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("Original.lrc"),
        b"[00:01]A new day\n[00:03]We travel on",
    )
    .unwrap();
    let (mut controller, mut view) = (Controller::default(), reborn_ui::lyrics::View::default());
    let mut model = fixture.model();
    wait(&mut controller, &model, &mut view);
    assert!(matches!(view.state, State::Ready(_)), "{:?}", view.state);
    model.position_ms = 3200;
    assert!(controller.tick(&model, &mut view));
    assert_eq!(view.active(&model), Some(1));
    assert!(
        !controller.tick(&model, &mut view),
        "unchanged lines do not request redraws"
    );
    model.position_ms = 1500;
    controller.tick(&model, &mut view);
    assert_eq!(view.active(&model), Some(0));
    assert!(controller.quiesce());
}

#[test]
fn missing_invalid_and_oversized_files_do_not_change_playback() {
    let fixture = Fixture::new();
    for contents in [
        None,
        Some(vec![0xff]),
        Some(vec![b'x'; reborn_core::lyrics::MAX_BYTES + 1]),
    ] {
        let sidecar = fixture.root.join("Original.lrc");
        if let Some(bytes) = contents.as_ref() {
            fs::write(&sidecar, bytes).unwrap();
        }
        let mut model = fixture.model();
        model.playback = PlaybackState::Playing;
        model.position_ms = 42_000;
        let (mut controller, mut view) =
            (Controller::default(), reborn_ui::lyrics::View::default());
        wait(&mut controller, &model, &mut view);
        assert_eq!(model.position_ms, 42_000);
        assert_eq!(model.playback, PlaybackState::Playing);
        if contents.is_none() {
            assert!(matches!(view.state, State::Missing));
        } else {
            assert!(matches!(view.state, State::Failed(_)), "{:?}", view.state);
        }
    }
}

#[test]
fn track_change_and_storage_loss_clear_the_previous_document() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("Original.LRC"), b"[00:00]Only this song").unwrap();
    let mut model = fixture.model();
    let (mut controller, mut view) = (Controller::default(), reborn_ui::lyrics::View::default());
    wait(&mut controller, &model, &mut view);
    assert!(matches!(view.state, State::Ready(_)));
    model.queue[0].path = fixture.root.join("Absent.mp3");
    controller.tick(&model, &mut view);
    // Loading, or what a quick reader has answered within this tick.
    assert!(!matches!(view.state, State::Ready(_)), "{:?}", view.state);
    let key = Key::new(&model.queue[0], &model.sources);
    assert!(view.key.as_ref() == Some(&key), "the old song's key");
    assert_eq!(view.active(&model), None);
    model.queue[0].online = false;
    controller.tick(&model, &mut view);
    assert!(matches!(view.state, State::Missing));
    assert!(view.key.is_none());
}

#[test]
fn closing_lyrics_cancels_and_normal_playback_never_starts_a_reader() {
    let fixture = Fixture::new();
    let mut model = fixture.model();
    model.screen = Screen::NowPlaying;
    let (mut controller, mut view) = (Controller::default(), reborn_ui::lyrics::View::default());
    assert!(!controller.tick(&model, &mut view));
    assert!(controller.worker.is_none());
    model.screen = Screen::Lyrics;
    wait(&mut controller, &model, &mut view);
    model.screen = Screen::NowPlaying;
    controller.tick(&model, &mut view);
    assert!(controller.key.is_none());
    assert!(view.key.is_none());
}

#[test]
fn shown_lyrics_keep_the_screen_on_only_while_the_music_plays() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("Original.lrc"), b"[00:01]A new day\n").unwrap();
    let (mut controller, mut view) = (Controller::default(), reborn_ui::lyrics::View::default());
    let mut model = fixture.model();
    wait(&mut controller, &model, &mut view);
    assert!(
        !keeps_screen_on(&model, &view),
        "paused: the screen times out"
    );
    model.playback = PlaybackState::Playing;
    assert!(keeps_screen_on(&model, &view), "Y2Linux #142: read along");
    model.screen = Screen::NowPlaying;
    assert!(!keeps_screen_on(&model, &view), "another screen times out");
    model.screen = Screen::Lyrics;
    view.publish(None, State::Missing);
    assert!(
        !keeps_screen_on(&model, &view),
        "no lyrics: nothing to read"
    );
    assert!(controller.quiesce());
}

#[test]
fn the_listeners_own_file_always_comes_before_lyrics_found_online() {
    let mut fixture = Fixture::new();
    fixture.track.artist = "Ann".into();
    fixture.track.title = "Home".into();
    fixture.track.duration_ms = 60_000;
    let folder = fixture.root.join("found");
    let question = reborn_platform::lrclib::Question::of(&fixture.track).unwrap();
    let kept = folder.join(reborn_store::sha256(question.key().as_bytes()) + ".json");
    reborn_core::atomic_write(&kept, br#"{"lyrics":"[00:01]From online"}"#).unwrap();
    let shown = |file: Option<&str>| {
        let own = fixture.root.join("Original.lrc");
        match file {
            Some(text) => fs::write(own, text).unwrap(),
            None => drop(fs::remove_file(own)),
        }
        let mut controller = Controller::new(folder.clone());
        let mut view = reborn_ui::lyrics::View::default();
        wait(&mut controller, &fixture.model(), &mut view);
        match view.state {
            State::Ready(lyrics) => (lyrics.online, lyrics.document.lines[0].text.to_string()),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(shown(Some("[00:01]Mine")), (false, "Mine".into()));
    assert_eq!(
        shown(Some("Mine, untimed")),
        (false, "Mine, untimed".into())
    );
    assert_eq!(shown(None), (true, "From online".into()));
    assert_eq!(
        shown(Some(" \n")),
        (true, "From online".into()),
        "an empty file"
    );
}

/// What a file of these bytes beside the song shows, with `online` kept from before.
fn shown(own: &[u8], online: Option<&str>) -> State {
    let mut fixture = Fixture::new();
    fixture.track.artist = "Ann".into();
    fixture.track.title = "Home".into();
    fixture.track.duration_ms = 60_000;
    let folder = fixture.root.join("found");
    if let Some(text) = online {
        let question = reborn_platform::lrclib::Question::of(&fixture.track).unwrap();
        let kept = folder.join(reborn_store::sha256(question.key().as_bytes()) + ".json");
        let text = serde_json::json!({ "lyrics": text }).to_string();
        reborn_core::atomic_write(&kept, text.as_bytes()).unwrap();
    }
    fs::write(fixture.root.join("Original.lrc"), own).unwrap();
    let mut controller = Controller::new(folder);
    let mut view = reborn_ui::lyrics::View::default();
    wait(&mut controller, &fixture.model(), &mut view);
    view.state
}
fn first_line(state: &State) -> Option<(bool, &str)> {
    match state {
        State::Ready(l) => Some((l.online, &*l.document.lines[0].text)),
        _ => None,
    }
}

#[test]
fn files_of_older_windows_tools_are_read() {
    let text = "[00:01]Déjà vu – ça va\n";
    let wide: Vec<u16> = text.encode_utf16().collect();
    let little = wide.iter().flat_map(|u| u.to_le_bytes());
    let big = wide.iter().flat_map(|u| u.to_be_bytes());
    for bytes in [
        text.as_bytes().to_vec(),
        b"[00:01]D\xe9j\xe0 vu \x96 \xe7a va\r\n".to_vec(),
        [0xff, 0xfe].into_iter().chain(little).collect(),
        [0xfe, 0xff].into_iter().chain(big).collect(),
    ] {
        let state = shown(&bytes, None);
        let line = first_line(&state);
        assert_eq!(line, Some((false, "Déjà vu – ça va")), "{state:?}");
    }
}

#[test]
fn a_file_that_cannot_be_used_does_not_hide_lyrics_found_online() {
    let large = vec![b'x'; reborn_core::lyrics::MAX_BYTES + 1];
    let state = shown(&large, Some("[00:01]From online"));
    assert_eq!(first_line(&state), Some((true, "From online")), "{state:?}");
    let state = shown(&large, None);
    assert!(matches!(state, State::Failed(_)), "it is said: {state:?}");
}
