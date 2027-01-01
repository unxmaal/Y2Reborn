use super::{main_loop_interval, title_interval};
use std::time::Duration;

#[test]
fn screen_off_wakes_less_but_stays_responsive() {
    assert_eq!(
        main_loop_interval(false, false, false, false, false, Duration::ZERO),
        Duration::from_millis(250)
    );
    assert_eq!(
        main_loop_interval(true, true, false, false, false, Duration::ZERO),
        Duration::from_secs(1)
    );
    assert_eq!(
        main_loop_interval(false, true, false, false, false, Duration::from_millis(16)),
        Duration::from_millis(18)
    );
    assert_eq!(
        main_loop_interval(false, true, false, false, false, Duration::from_millis(40)),
        Duration::ZERO
    );
    // A glide keeps frames coming, even with nothing marked dirty yet
    // (Cover Flow measured ~10 fps without this), and the page flip paces
    // them rather than the calm 34-ms budget (27 fps measured on 24).
    assert_eq!(
        main_loop_interval(false, false, true, false, false, Duration::from_millis(6)),
        Duration::from_millis(6)
    );
    assert_eq!(
        main_loop_interval(false, true, true, false, true, Duration::from_millis(16)),
        Duration::ZERO
    );
    assert!(super::frame_gap(true) < Duration::from_micros(15_800));
    // Screen off never animates.
    assert_eq!(
        main_loop_interval(true, false, true, false, false, Duration::ZERO),
        Duration::from_secs(1)
    );
}

#[test]
fn a_film_between_two_pictures_is_looked_at_again_shortly_without_spinning() {
    // Nothing to draw yet (not dirty) and the frame gap long over: the loop waits a moment.
    assert_eq!(
        main_loop_interval(false, false, true, false, true, Duration::from_millis(40)),
        Duration::from_millis(5)
    );
    // A new picture (dirty) is drawn at once.
    assert_eq!(
        main_loop_interval(false, true, true, false, true, Duration::from_millis(40)),
        Duration::ZERO
    );
}

#[test]
fn dark_playback_wakes_twice_a_second_and_lit_playback_stays_quick() {
    assert_eq!(
        main_loop_interval(true, false, false, false, true, Duration::ZERO),
        Duration::from_millis(500)
    );
    // A dirty model or a glide changes nothing while dark.
    assert_eq!(
        main_loop_interval(true, true, true, false, true, Duration::ZERO),
        Duration::from_millis(500)
    );
    assert_eq!(
        main_loop_interval(false, false, false, false, true, Duration::ZERO),
        Duration::from_millis(50)
    );
}

#[test]
fn a_sliding_title_is_drawn_at_the_calm_rate_paused_or_playing() {
    let ms = Duration::from_millis;
    for resting in [ms(250), ms(50)] {
        assert_eq!(title_interval(resting, true, ms(4)), ms(30));
        assert_eq!(title_interval(resting, true, ms(40)), ms(0));
        assert_eq!(title_interval(resting, false, ms(4)), resting);
    }
    assert_eq!(title_interval(ms(8), true, ms(4)), ms(8));
}

#[test]
fn a_title_that_nobody_draws_never_keeps_the_loop_from_waiting() {
    let ms = Duration::from_millis;
    for resting in [ms(250), ms(50)] {
        for since in [ms(90), ms(1_000), Duration::from_secs(3_600)] {
            assert_eq!(title_interval(resting, true, since), resting);
        }
    }
}

#[test]
fn a_moving_picture_keeps_its_pace_while_nothing_plays() {
    // Y2Reborn #374: 4 frames a second when paused, 20 when playing.
    let paused = main_loop_interval(false, false, false, true, false, Duration::ZERO);
    let playing = main_loop_interval(false, false, false, true, true, Duration::ZERO);
    assert_eq!(paused, playing);
    // Nothing moves in the dark.
    assert_eq!(
        main_loop_interval(true, false, false, true, false, Duration::ZERO),
        Duration::from_secs(1)
    );
}
