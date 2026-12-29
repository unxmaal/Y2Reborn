//! Skips and the times of plays, with and without a set clock.
use super::*;
use reborn_core::listen::{End, Heard};
use reborn_core::play_stats::PlayStats;

fn left(p: &Player, left_at_ms: u64, end: End) -> Heard {
    Heard {
        path: p.rt.model.library.tracks[0].path.clone(),
        entry: 1,
        duration_ms: 200_000,
        left_at_ms,
        end,
        started_ms: 0,
        ended_ms: 50_000,
    }
}
fn saved(p: &Player) -> Value {
    let bytes = fs::read(p.root.join(scrobbling::PLAY_STATS)).unwrap_or_default();
    let all: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let song = p.rt.model.library.tracks[0].path.to_str().unwrap();
    all["songs"][song].clone()
}
fn player(name: &str) -> Player {
    let mut p = quiet_player(name);
    p.rt.model.library.tracks[0].duration_ms = 200_000;
    p
}

#[test]
fn next_soon_after_the_start_is_a_skip_and_saved_with_the_checkpoint() {
    let mut p = player("heard-skip");
    for (at, end) in [
        (1_999, End::Next),
        (20_000, End::Next),
        (9_000, End::Other),
        (200_000, End::Finished),
    ] {
        p.rt.note_left(&left(&p, at, end));
    }
    p.rt.checkpoint();
    assert_eq!(saved(&p), Value::Null);
    for at in [2_000, 19_999] {
        p.rt.note_left(&left(&p, at, End::Next));
    }
    assert_eq!(saved(&p), Value::Null, "not a write for each press");
    assert!(p.rt.dirty.checkpoint_due());
    p.rt.checkpoint();
    assert_eq!(saved(&p)["skips"], 2);
}

#[test]
fn a_time_comes_once_the_clock_is_set_and_never_from_a_clock_that_is_not() {
    let mut p = player("heard-clock");
    let song = p.rt.model.library.tracks[0].clone();
    p.rt.model.play_stats.record(&song);
    p.rt.note_play(song.path.clone(), 100_000, None);
    p.rt.note_left(&left(&p, 5_000, End::Next));
    p.rt.checkpoint();
    assert_eq!(
        (saved(&p)["plays"].clone(), saved(&p)["at"].clone()),
        (json!(1), Value::Null)
    );
    // The clock is set 10 minutes later: the play was 10 minutes ago.
    p.rt.stamp_heard(700_000, Some(1_800_000_000));
    p.rt.checkpoint();
    assert_eq!(saved(&p)["at"], 1_799_999_400);
    assert_eq!(saved(&p)["skipped_at"], 1_800_000_000 - 650);
    let p = PlayStats::load(&p.root.join(scrobbling::PLAY_STATS));
    assert_eq!(p.plays(&song), 1);
}
