use super::*;
use reborn_core::RADIO_SOURCE;

fn restored() -> AppModel {
    // What `AppModel::restore` leaves after a restart: a song queued, paused, no session yet.
    AppModel {
        queue: vec![Track {
            id: 7,
            album: "Album".into(),
            artist: "Artist".into(),
            ..Default::default()
        }],
        queue_entry_ids: vec![QueueEntryId(1)],
        playback: PlaybackState::Paused,
        ..Default::default()
    }
}

fn ask(model: &AppModel, shown: Option<ArtOwner>, asked: &mut Option<u64>) -> Option<artwork::Job> {
    playing_job(model, shown, asked, Path::new("/cache"))
}

fn key(model: &AppModel) -> u64 {
    playing_key(art_owner_of(model).unwrap())
}

#[test]
fn the_restored_song_asks_for_its_picture_once() {
    let model = restored();
    let mut asked = None;
    let job = ask(&model, None, &mut asked).expect("a restored song needs its picture");
    assert_eq!(job.thumb, key(&model));
    assert_eq!(asked, Some(job.thumb));
    // A song without a cover, or a decode that failed, is not asked for again.
    assert!(ask(&model, None, &mut asked).is_none());
}

#[test]
fn the_restored_song_waits_for_the_library_before_asking() {
    // Y2Linux #181: the session keeps the queue by reference (source, path, id), size and time
    // empty until the library fills them in. Asked then, the file never matched and the cover
    // stayed away until Play, on every start.
    let mut model = restored();
    model.queue[0].path = "/media/sd/Album/01 Song.flac".into();
    let mut asked = None;
    assert!(model.current_is_stub());
    assert!(ask(&model, None, &mut asked).is_none());
    assert_eq!(asked, None, "not counted as asked");
    // Rehydrated from the library: asked now, once.
    model.queue[0].size = 27_195;
    model.queue[0].mtime = 1_791_908_532_000_000_000;
    assert!(ask(&model, None, &mut asked).is_some());
    assert!(ask(&model, None, &mut asked).is_none());
}

#[test]
fn a_song_is_asked_again_once_its_answer_may_be_another() {
    let model = restored();
    let mut asked = None;
    // Cold start: asked before the card is there, the reply is empty and nothing is shown.
    assert!(ask(&model, None, &mut asked).is_some());
    assert!(ask(&model, None, &mut asked).is_none());
    // The card mounts (or the library is published again, or the picture was dropped): the
    // runtime forgets what it asked, and the same song is asked for again, once.
    asked = None;
    assert!(ask(&model, None, &mut asked).is_some());
    assert!(ask(&model, None, &mut asked).is_none());
    // A cover that is on screen is not asked for again.
    asked = None;
    assert!(ask(&model, art_owner_of(&model), &mut asked).is_none());
}

#[test]
fn a_song_asks_once_its_sound_plays_not_while_it_opens() {
    // Read while the song opens, the cover made a skip's sound late (reports 2026-11-06, F69).
    let mut asked = None;
    let mut model = restored();
    model.playback = PlaybackState::Buffering;
    assert!(ask(&model, None, &mut asked).is_none());
    assert_eq!(asked, None, "not counted as asked");
    model.playback = PlaybackState::Playing;
    assert!(ask(&model, None, &mut asked).is_some());
}

#[test]
fn nothing_and_a_station_ask_for_no_song_picture() {
    let mut asked = None;
    assert!(ask(&AppModel::default(), None, &mut asked).is_none());
    let mut station = restored();
    station.queue[0].source_id = RADIO_SOURCE.into();
    assert!(
        ask(&station, None, &mut asked).is_none(),
        "a station has its logo"
    );
    assert_eq!(asked, None, "nothing was asked for");
}

#[test]
fn every_entry_of_the_queue_has_a_picture_of_its_own() {
    // The same song queued twice, and two songs of one album with pictures of their own.
    let owners = [
        (QueueEntryId(1), 7),
        (QueueEntryId(2), 7),
        (QueueEntryId(1), 8),
        (QueueEntryId(2), 8),
    ];
    let keys: std::collections::HashSet<u64> = owners.into_iter().map(playing_key).collect();
    assert_eq!(keys.len(), owners.len());
}

/// The cover's life from boot to Next, with the real decisions in the order `Runtime` takes them:
/// `show_art` records the owner, `hold_art` keeps the picture of the same song (`keeps_art`).
#[test]
fn the_cover_stays_from_boot_through_play_and_seeks_and_goes_with_next() {
    use crate::runtime::keeps_art;
    let mut model = restored();
    model.queue.push(Track {
        id: 9,
        ..Default::default()
    });
    model.queue_entry_ids.push(QueueEntryId(2));
    let mut asked = None;
    // Boot: the restored song, paused.
    let first = ask(&model, None, &mut asked).unwrap().thumb;
    let shown = answered(&model, first);
    assert_eq!(shown, art_owner_of(&model));
    // Play and seeks open the same song again and again: it is neither blanked nor asked for.
    model.playback = PlaybackState::Playing;
    for generation in 1..5 {
        model.generation = generation;
        assert!(keeps_art(shown, art_owner_of(&model)), "{generation}");
        assert!(ask(&model, shown, &mut asked).is_none(), "{generation}");
    }
    // The gapless boundary: the next song's picture, while the last one's is still held.
    model.apply(Event::TrackBoundary {
        generation: model.generation,
        next_entry_id: Some(QueueEntryId(2)),
        next_track_id: Some(9),
        output_position_ms: 0,
    });
    assert!(!keeps_art(shown, art_owner_of(&model)));
    assert!(ask(&model, shown, &mut asked).is_none(), "its sound first");
    model.playback = PlaybackState::Playing;
    let second = ask(&model, shown, &mut asked).unwrap().thumb;
    assert_ne!(second, first);
    assert_eq!(answered(&model, second), Some((QueueEntryId(2), 9)));
    // The first song's picture, decoded too late, is nobody's.
    assert_eq!(answered(&model, first), None);
}

#[test]
fn songs_in_the_dark_ask_for_no_picture_until_the_screen_lights() {
    // Each job takes a lease for which the kernel brings all four cores back (y2r-dt9j).
    let mut model = restored();
    model.playback = PlaybackState::Playing;
    model.screen_off = true;
    let (mut asked, mut jobs) = (None, 0);
    for song in 1..=35 {
        model.queue[0].id = song;
        model.queue_entry_ids[0] = QueueEntryId(song as u64);
        for _pass in 0..10 {
            jobs += usize::from(ask(&model, None, &mut asked).is_some());
        }
    }
    model.screen_off = false;
    let lit = usize::from(ask(&model, None, &mut asked).is_some());
    assert_eq!((jobs, lit), (0, 1), "(jobs in the dark, jobs on waking)");
}
