//! What the FM page says when its search or its list fails: plain words, and the reason in the log.
use super::*;
use std::io;

/// The errors logged for `event`.
fn logged(p: &Player, event: &str) -> Vec<String> {
    let events = p.rt.log.events(1000, Some("radio"), None, None);
    let found = events.iter().filter(|e| e.event == event);
    found.map(|e| e.fields["error"].to_string()).collect()
}

fn after(name: &str, result: io::Result<Vec<u32>>) -> Player {
    let mut p = quiet_player(name);
    p.rt.ui = Ui::default();
    p.rt.fm_search_done(result);
    p
}

#[test]
fn a_failed_fm_search_says_so_in_plain_words_and_logs_the_reason() {
    for code in [2, 5, 13, 16] {
        let error = io::Error::from_raw_os_error(code);
        let reason = error.to_string();
        let p = after("fm-search-failed", Err(error));
        assert_eq!(p.rt.ui.notice, "FM search failed. Try again.");
        let logged = logged(&p, "fm_scan_failed");
        assert_eq!(logged.len(), 1);
        assert!(logged[0].contains(&reason), "{logged:?}");
    }
    let p = after("fm-search-lost", Err(io::Error::other("no answer")));
    assert_eq!(p.rt.ui.notice, "FM search failed. Try again.");
}

#[test]
fn a_stopped_fm_search_is_not_called_a_failure() {
    let stopped = io::Error::from_raw_os_error(125);
    let p = after("fm-search-stopped", Err(stopped));
    assert_eq!(p.rt.ui.notice, "Search stopped");
}

#[test]
fn fm_stations_that_cannot_be_saved_are_told_in_plain_words_and_the_reason_is_logged() {
    let mut p = quiet_player("fm-save-failed");
    p.rt.ui = Ui::default();
    // A file where the folder should be: nobody can write below it, root neither.
    let state = p.root.join("state");
    let _ = fs::remove_dir_all(&state);
    fs::write(&state, "").unwrap();
    p.rt.fm_search_done(Ok(vec![98_500]));
    assert_eq!(p.rt.ui.notice, "Couldn't save the FM stations.");
    let logged = logged(&p, "fm_save_failed");
    assert_eq!(logged.len(), 1);
    assert!(logged[0].contains("os error"), "{logged:?}");
}
