//! Turning off and restarting when the platform does not take the request. Nothing here can turn
//! off a computer: the request is a function of the test's.
use super::*;

#[test]
fn a_failed_shutdown_request_says_so_and_does_not_leave_a_dark_player() {
    let off = "Couldn't turn off yet. Try again in a moment.";
    let restart = "Couldn't restart yet. Try again in a moment.";
    for (effect, text) in [(Effect::PowerOff, off), (Effect::Reboot, restart)] {
        let mut p = quiet_player("shutdown-failed");
        p.rt.request_shutdown = |_| Err("Connection refused (os error 111)".into());
        p.rt.model.screen_off = true;
        p.rt.ui = Ui::default();
        let error = p.rt.effect(effect).unwrap_err();
        assert_eq!(p.rt.ui.notice, text);
        assert!(!p.rt.model.screen_off, "dark");
        assert!(p.rt.model.platform.shutting_down.is_none());
        // Whoever shows the error shows the same.
        p.rt.fail("power", error);
        assert_eq!(p.rt.ui.notice, text);
    }
}

#[test]
fn a_shutdown_request_that_was_taken_changes_nothing_itself() {
    let mut p = quiet_player("shutdown-taken");
    p.rt.request_shutdown = |restart| match restart {
        true => Ok(()),
        false => Err("the wrong one".into()),
    };
    p.rt.model.screen_off = true;
    p.rt.ui = Ui::default();
    assert_eq!(p.rt.effect(Effect::Reboot), Ok(()));
    assert!(p.rt.model.screen_off);
    assert_eq!(p.rt.ui.notice, "");
}

#[test]
fn a_music_folder_that_cannot_be_made_is_a_log_line_and_not_the_end() {
    let p = quiet_player("music-folder");
    let failures = |p: &Player| {
        let events = p.rt.log.events(1000, Some("storage"), None, None);
        let failed = events.iter().filter(|e| e.event == "music_folder_failed");
        failed.count()
    };
    let folder = p.root.join("music/new");
    make_music_folder(&folder, &p.rt.log);
    assert!(folder.is_dir());
    assert_eq!(failures(&p), 0);
    // Below a file nobody can make one, root neither.
    fs::write(p.root.join("file"), "").unwrap();
    make_music_folder(&p.root.join("file/music"), &p.rt.log);
    assert_eq!(failures(&p), 1);
}
