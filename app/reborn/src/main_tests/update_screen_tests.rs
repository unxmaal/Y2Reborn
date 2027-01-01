use super::{update_notice, update_screen_waits, update_watch_due, UpdateNotice, UPDATE_WATCH};
use reborn_core::PlatformTask::{Refresh, ReportSend, UpdateApply, UpdateStage};

#[test]
fn the_update_screen_never_stands_without_an_update_task() {
    // Update Now while a status observation ran: the stage task was
    // dropped and the screen stood at step 1 until a restart.
    assert!(update_screen_waits(true, false, None, None));
    assert!(update_screen_waits(true, false, Some(Refresh), None));
    assert!(update_screen_waits(
        true,
        false,
        Some(ReportSend(reborn_core::platform::ReportTopic::Other)),
        None
    ));
    // Queued behind another task, running, or restarting to install: fine.
    assert!(!update_screen_waits(
        true,
        false,
        Some(Refresh),
        Some(UpdateStage(None))
    ));
    assert!(!update_screen_waits(
        true,
        false,
        Some(UpdateStage(None)),
        None
    ));
    assert!(!update_screen_waits(true, false, Some(UpdateApply), None));
    assert!(!update_screen_waits(true, true, None, None));
    assert!(!update_screen_waits(false, false, None, None));
}

#[test]
fn an_update_is_announced_once_per_version_and_only_when_asked() {
    // Y2Reborn #97: opt-in notifications; a restart or a new Wi-Fi connection does not repeat one.
    use reborn_core::{platform::UpdatePhase, Screen, Settings};
    let available = |v: &str| UpdatePhase::Available { version: v.into() };
    let mut settings = Settings::default();
    assert!(!settings.update_notifications);
    assert_eq!(
        update_notice(&settings, &available("9.3.19"), Screen::Home),
        UpdateNotice::None
    );
    settings.update_notifications = true;
    assert_eq!(
        update_notice(&settings, &available("9.3.19"), Screen::Home),
        UpdateNotice::Show("9.3.19".into())
    );
    // On Software Update it is on screen already: kept without a toast.
    assert_eq!(
        update_notice(&settings, &available("9.3.19"), Screen::Update),
        UpdateNotice::Record("9.3.19".into())
    );
    settings.update_announced = "9.3.19".into();
    assert_eq!(
        update_notice(&settings, &available("9.3.19"), Screen::Home),
        UpdateNotice::None
    );
    assert_eq!(
        update_notice(&settings, &available("9.3.20"), Screen::NowPlaying),
        UpdateNotice::Show("9.3.20".into())
    );
    for phase in [
        UpdatePhase::UpToDate,
        UpdatePhase::Unknown,
        UpdatePhase::Checking,
    ] {
        assert_eq!(
            update_notice(&settings, &phase, Screen::Home),
            UpdateNotice::None
        );
    }
}

#[test]
fn with_notifications_on_any_screen_looks_for_the_daily_check_while_online() {
    // The daily check runs once Wi-Fi is online; before, only Settings pages observed the
    // platform, so its answer reached Reborn only when Settings was opened (Y2Reborn #97).
    use std::time::Duration;
    let mut settings = reborn_core::Settings::default();
    assert!(!update_watch_due(&settings, true, true, UPDATE_WATCH));
    settings.update_notifications = true;
    assert!(update_watch_due(&settings, true, true, UPDATE_WATCH));
    assert!(!update_watch_due(&settings, true, false, UPDATE_WATCH));
    // Without the daily check nothing new can be there.
    assert!(!update_watch_due(&settings, false, true, UPDATE_WATCH));
    assert!(!update_watch_due(
        &settings,
        true,
        true,
        UPDATE_WATCH - Duration::from_secs(1)
    ));
    assert!(UPDATE_WATCH <= Duration::from_secs(300));
}

#[test]
fn a_release_that_went_back_is_remembered_and_said_again_only_after_another_try() {
    use reborn_core::platform::{FailedUpdate, UpdatePhase, UpdateState};
    let failed = |sequence: i64, version: &str| FailedUpdate {
        sequence,
        version: Some(version.into()),
    };
    let offer = |sequence, version: &str| UpdateState {
        phase: UpdatePhase::Available {
            version: version.into(),
        },
        offered_sequence: Some(sequence),
        ..Default::default()
    };
    let back = |f| UpdateState {
        went_back: Some(f),
        ..Default::default()
    };
    let mut settings = reborn_core::Settings::default();
    assert!(!settings.note_update(&offer(23103, "1.1.0")));
    assert!(settings.note_update(&back(failed(23103, "1.1.0"))));
    assert!(!settings.update_failure_seen);
    settings.update_failure_seen = true;
    assert!(!settings.note_update(&back(failed(23103, "1.1.0"))));
    assert!(settings.update_failure_seen);
    // The platform forgets the number with the next download; the player does not.
    assert!(settings.failed_before(&offer(23103, "1.1.0")).is_some());
    assert_eq!(settings.failed_before(&offer(23104, "1.1.1")), None);
    // The same number of the other source is another release.
    assert_eq!(settings.failed_before(&offer(23103, "9.3.20")), None);
    // Right after a check the number is not there yet.
    let mut checked = offer(23103, "1.1.0");
    checked.offered_sequence = None;
    assert!(settings.failed_before(&checked).is_some());
    // Tried again: if it goes back again, that is said again.
    let ready = UpdateState {
        phase: UpdatePhase::ReadyToInstall,
        ..Default::default()
    };
    assert!(settings.note_update(&ready) && !settings.note_update(&ready));
    assert!(!settings.note_update(&back(failed(23103, "1.1.0"))));
    assert!(!settings.update_failure_seen);
    // Others after it: said each time, and the list stays short.
    for n in 0..20 {
        settings.update_failure_seen = true;
        assert!(settings.note_update(&back(failed(23104 + n, "1.2.0"))));
        assert!(!settings.update_failure_seen);
    }
    assert!(settings.update_failures.len() <= 8);
    assert!(settings.failed_before(&offer(23123, "1.2.0")).is_some());
    // Not announced as news either.
    settings.update_notifications = true;
    let notice = |v: &str| {
        let phase = UpdatePhase::Available { version: v.into() };
        update_notice(&settings, &phase, reborn_core::Screen::Home)
    };
    assert_eq!(notice("1.2.0"), UpdateNotice::None);
    assert_eq!(notice("1.3.0"), UpdateNotice::Show("1.3.0".into()));
}
