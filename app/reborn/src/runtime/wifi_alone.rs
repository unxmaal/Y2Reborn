//! Wi-Fi without a network switches itself off, and stays off until the listener switches it on.
use crate::*;
use reborn_platform::wifi::{JoinOutcome, Status};

/// Long enough for a restarting router's short gap, short enough for the battery.
pub(crate) const ALONE_LIMIT: Duration = Duration::from_secs(180);
/// Wi-Fi is on by then, or it does not come.
const COMES_ON: Duration = Duration::from_secs(20);
const NOTICE: &str = "Wi-Fi off: no network found";

/// How long Wi-Fi has been on without a network. Sleep and the platform's own switching (a restart,
/// a rest during Bluetooth music) only interrupt it: a network ends it, or the listener.
#[derive(Default)]
pub(crate) struct WifiAlone {
    since: Option<Instant>,
    before: Duration,
    own: Own,
    rest_since: Option<Instant>,
    /// An app searches: that is no waiting for a network.
    searching: bool,
    /// A search had woken Wi-Fi, and it is wanted for more now.
    keep: bool,
}

/// What the player did with Wi-Fi by itself.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Own {
    #[default]
    Nothing,
    /// Switched it off; the worker has not said so yet.
    Asked,
    /// Woke it for a search.
    Woke,
    /// The search is over: off again as soon as the worker takes it.
    Rest,
}

impl WifiAlone {
    pub(crate) fn look(&mut self, state: &Status, now: Instant) {
        if state.state == "COMPLETED" {
            self.again();
        } else if !state.enabled || self.searching {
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

    /// The whole time again; what a search woke stays on.
    fn again(&mut self) {
        (self.since, self.before) = (None, Duration::ZERO);
        if matches!(self.own, Own::Woke | Own::Rest) {
            (self.own, self.keep) = (Own::Nothing, true);
        }
    }
}

impl Runtime {
    /// The listener switched Wi-Fi, searched or joined: the time starts anew.
    pub(crate) fn wifi_by_hand(&mut self) {
        let woke = matches!(self.wifi_alone.own, Own::Woke | Own::Rest);
        self.wifi_alone = WifiAlone {
            keep: woke || self.wifi_alone.keep,
            searching: self.wifi_alone.searching,
            ..Default::default()
        };
        self.wifi_alone_untold = false;
        self.mark_wifi(false);
    }

    /// Wi-Fi for a search of an app: it is on, or it went off by itself. The listener's own "off"
    /// stays.
    #[cfg_attr(not(test), allow(dead_code))] // The search itself comes with near-host.
    pub(crate) fn wifi_wake_for_search(&mut self) -> Result<(), String> {
        let own = self.wifi_alone.own;
        if own == Own::Asked || !self.wifi_state.enabled {
            if own == Own::Nothing && !self.model.wifi_off_by_itself {
                return Err("Wi-Fi is off".into());
            }
            self.send_wifi(wifi::Command::Wake(true))?;
            self.wifi_alone.own = Own::Woke;
        } else if own == Own::Rest {
            self.wifi_alone.own = Own::Woke;
        }
        self.wifi_alone.searching = true;
        Ok(())
    }

    /// The search is over: Wi-Fi that it woke goes off again, unless it found a network.
    #[cfg_attr(not(test), allow(dead_code))] // The search itself comes with near-host.
    pub(crate) fn wifi_rest_after_search(&mut self) {
        self.wifi_alone.searching = false;
        if self.wifi_alone.own == Own::Woke {
            self.wifi_alone.own = Own::Rest;
            self.wifi_alone.rest_since = Some(Instant::now());
        }
    }

    fn mark_wifi(&mut self, by_itself: bool) {
        if self.model.wifi_off_by_itself != by_itself {
            self.model.wifi_off_by_itself = by_itself;
            self.dirty.mark_persistence();
        }
    }

    /// What became of the player's own switching. A search does not save its "on", so a network
    /// that is to stay does.
    fn wifi_own_tick(&mut self, now: Instant) {
        let on = self.wifi_state.enabled;
        let rests = self.wifi_alone.rest_since;
        match self.wifi_alone.own {
            Own::Asked if !on => {
                self.wifi_alone.own = Own::Nothing;
                self.mark_wifi(true);
            }
            Own::Asked if self.wifi_state.error.is_some() => self.wifi_alone.own = Own::Nothing,
            // Not before it is seen on: its "off" would be taken for the end of this.
            Own::Rest if on && self.send_wifi(wifi::Command::Wake(false)).is_ok() => {
                self.wifi_alone.own = Own::Asked;
            }
            // It never came on, or a sleep took it down.
            Own::Rest if !on && rests.is_some_and(|at| now >= at + COMES_ON) => {
                self.wifi_alone.own = Own::Nothing;
            }
            Own::Nothing if on => self.mark_wifi(false),
            _ => {}
        }
        if self.wifi_alone.keep {
            let found = self.wifi_state.state == "COMPLETED";
            let kept = found && self.send_wifi(wifi::Command::Power(true)).is_ok();
            self.wifi_alone.keep = on && !kept;
        }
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
            self.wifi_alone.again();
        }
        self.wifi_alone.look(&self.wifi_state, now);
        self.wifi_own_tick(now);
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
        self.wifi_alone = WifiAlone {
            own: Own::Asked,
            ..Default::default()
        };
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
