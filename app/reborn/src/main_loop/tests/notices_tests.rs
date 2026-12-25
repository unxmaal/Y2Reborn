//! `tell` and `tell_volume` show what `flash` and `show_volume` showed.
use super::*;

/// The notice on a fresh screen after `say`, and when it ends.
fn shown(p: &mut Player, say: impl FnOnce(&mut Runtime)) -> (String, Instant) {
    p.rt.ui = Ui::default();
    say(&mut p.rt);
    let until = p.rt.ui.notice_until.expect("a notice with an end");
    (p.rt.ui.notice.clone(), until)
}

#[test]
fn a_notice_is_shown_as_before() {
    let mut p = quiet_player("tell-notice");
    let (before, until_before) = shown(&mut p, |rt| rt.ui.flash("Book finished"));
    let (after, until_after) = shown(&mut p, |rt| rt.tell("Book finished"));
    assert_eq!(after, before);
    let apart = until_after.saturating_duration_since(until_before);
    assert!(apart < Duration::from_millis(50), "{apart:?}");
}

#[test]
fn the_volume_line_is_shown_as_before() {
    let mut p = quiet_player("tell-volume");
    p.rt.ui = Ui::default();
    p.rt.ui.show_volume();
    let before = p.rt.ui.volume_visibility();
    p.rt.ui = Ui::default();
    assert_eq!(p.rt.ui.volume_visibility(), 0.);
    p.rt.tell_volume();
    assert_eq!(p.rt.ui.volume_visibility(), before);
}
