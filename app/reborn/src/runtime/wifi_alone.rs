//! Wi-Fi without a network switches itself off, and stays off until the listener switches it on.
use crate::*;
use reborn_platform::wifi::{JoinOutcome, Status};

/// Long enough for a restarting router's short gap, short enough for the battery.
pub(crate) const ALONE_LIMIT: Duration = Duration::from_secs(180);
const NOTICE: &str = "Wi-Fi off: no network found";

/// How long Wi-Fi has been on without a network. Sleep and the platform's own switching (a restart,
/// a rest during Bluetooth music) only interrupt it: a network ends it, or the listener.
#[derive(Default)]
pub(crate) struct WifiAlone {
    since: Option<Instant>,
    before: Duration,
}

impl WifiAlone {
    pub(crate) fn look(&mut self, state: &Status, now: Instant) {
        if state.state == "COMPLETED" {
            *self = Self::default();
        } else if !state.enabled {
            self.before = self.time(now);
            self.since = None;
        } else if self.since.is_none() {
            self.since = Some(now);
        }
    }

    pub(crate) fn time(&self, now: Instant) -> Duration {
        let running = self.since.map(|since| now.saturating_duration_since(since));
        self.before + running.unwrap_or_default()
    }
}

impl Runtime {
    /// The listener switched Wi-Fi, searched or joined: the time starts anew.
    pub(crate) fn wifi_by_hand(&mut self) {
        self.wifi_alone = WifiAlone::default();
        self.wifi_alone_untold = false;
    }

    pub(crate) fn wifi_alone_tick(&mut self, now: Instant) {
        self.wifi_alone_tell();
        let joining = self
            .wifi_state
            .join
            .as_ref()
            .is_some_and(|join| join.outcome == JoinOutcome::Checking);
        let looked_at = self.model.screen == Screen::Wifi && !self.model.screen_off;
        if looked_at || joining || self.wifi_state.scan.active() {
            self.wifi_alone = WifiAlone::default();
        }
        self.wifi_alone.look(&self.wifi_state, now);
        if self.headless
            || !self.wifi_state.enabled
            || self.model.platform.busy.is_some()
            || self.wifi_alone.time(now) < ALONE_LIMIT
        {
            return;
        }
        // The worker is busy: the next pass asks again.
        if self.send_wifi(wifi::Command::Power(false)).is_err() {
            return;
        }
        self.wifi_alone = WifiAlone::default();
        self.wifi_alone_untold = true;
        self.log.emit(
            Level::Info,
            "wifi",
            "off_without_network",
            "Wi-Fi switched off: no network for a while",
            None,
            json!({"seconds":ALONE_LIMIT.as_secs(),"dark":self.model.screen_off}),
        );
        self.wifi_alone_tell();
    }

    /// Said once, when somebody can see it.
    fn wifi_alone_tell(&mut self) {
        if self.wifi_alone_untold && !self.model.screen_off {
            self.wifi_alone_untold = false;
            self.tell(NOTICE);
            self.dirty.mark_render();
        }
    }
}
