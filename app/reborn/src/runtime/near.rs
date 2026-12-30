//! A search of the app in front: what is on the air and how strong. The app's own words with the
//! player are elsewhere; this decides whether it may, runs it, and ends it when nobody asks or
//! anything else needs the radio.
use crate::*;
use reborn_core::platform::LowBattery;
use reborn_platform::{wifi::JoinOutcome, Radio};

/// The access points are asked for this often.
const WIFI_EVERY: Duration = Duration::from_secs(4);
/// The age of a silent device grows: its list is given again this often.
const BLUETOOTH_EVERY: Duration = Duration::from_secs(1);
/// Nobody took what was heard for this long: search and light were forgotten.
const FORGOTTEN: Duration = Duration::from_secs(10);
/// A search that found no way to begin, or got no answer, by then has failed.
const BEGINS: Duration = Duration::from_secs(30);
/// A search that follows another at once: the radio service may still tell of the last.
const SETTLES: Duration = Duration::from_secs(3);
/// The light, from the last key or turn of the wheel.
const LIGHT: Duration = Duration::from_secs(5 * 60);

/// Why a search does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NearNo {
    RadioOff,
    BluetoothSound,
    Connecting,
    Hidden,
    Failed,
}

impl NearNo {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NearNo::RadioOff => "radio_off",
            NearNo::BluetoothSound => "bluetooth_sound",
            NearNo::Connecting => "connecting",
            NearNo::Hidden => "hidden",
            NearNo::Failed => "failed",
        }
    }
}

/// Why the light is not held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NearDark {
    Time,
    Hidden,
    Battery,
}

impl NearDark {
    #[allow(dead_code)] // The apps' protocol says it.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NearDark::Time => "time",
            NearDark::Hidden => "hidden",
            NearDark::Battery => "battery",
        }
    }
}

/// The whole list, each time.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NearHeard {
    Wifi(Vec<wifi::Heard>),
    Bluetooth(Vec<bluetooth::Heard>),
}

struct Search {
    radio: Radio,
    /// The last sign of life: its start, a scan's end, a strength.
    answered: Instant,
    /// Wi-Fi: when to scan next. Bluetooth: none once the radio service was asked.
    next: Option<Instant>,
    /// Bluetooth: the radio service said that it runs; what it says until then may be of the last.
    runs: bool,
    settled: Instant,
    /// Something is new for the caller, and when it was last given a list.
    news: bool,
    given: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Near {
    search: Option<Search>,
    ended: Option<NearNo>,
    /// The last list of access points that was looked at.
    wifi_run: u64,
    strengths: Vec<bluetooth::Strength>,
    /// The Bluetooth worker was too busy to hear of the end.
    stop_bluetooth: bool,
    light: bool,
    /// When the app's side last asked for anything: without it both end.
    asked: Option<Instant>,
    light_ended: Option<NearDark>,
}

#[cfg(test)]
impl Near {
    pub(crate) fn asked_at(&mut self, at: Instant) {
        self.asked = Some(at);
    }
}

#[cfg_attr(not(test), allow(dead_code))] // The apps' protocol calls these.
impl Runtime {
    /// Why this search may not run now. It scans nothing and wakes nothing.
    pub(crate) fn near_refusal(&self, radio: Radio, in_front: bool) -> Option<NearNo> {
        if !in_front || self.model.screen_off || self.sleep_prepared {
            return Some(NearNo::Hidden);
        }
        let to_headphones = matches!(self.model.output, AudioOutput::Bluetooth(_));
        let running = self.bt_state.pcms.iter().any(|p| p.running == Some(true));
        if running || (to_headphones && self.audible()) {
            return Some(NearNo::BluetoothSound);
        }
        // Whatever the platform does now may need the network, an update above all.
        if self.model.platform.busy.is_some() {
            return Some(NearNo::Connecting);
        }
        match radio {
            Radio::Wifi => self.near_wifi_refusal(),
            Radio::Bluetooth => self.near_bluetooth_refusal(),
        }
    }

    fn near_wifi_refusal(&self) -> Option<NearNo> {
        let state = &self.wifi_state;
        let joins = (state.join.as_ref()).is_some_and(|j| j.outcome == JoinOutcome::Checking);
        if self.wifi.is_none() || !state.available {
            Some(NearNo::Failed)
        } else if joins || state.scan.active() {
            Some(NearNo::Connecting)
        } else if state.enabled || self.wifi_may_wake() {
            None
        } else if self.bt_state.wifi_wanted {
            // Just back from a rest or a sleep, or the platform starts it anew.
            Some(NearNo::Connecting)
        } else {
            Some(NearNo::RadioOff)
        }
    }

    fn near_bluetooth_refusal(&self) -> Option<NearNo> {
        let state = &self.bt_state;
        let own = state.strengths.is_some();
        if self.bluetooth_off_by_user || !state.wanted {
            Some(NearNo::RadioOff)
        } else if self.bluetooth.is_none() || state.service == "failed" {
            Some(NearNo::Failed)
        } else if !state.powered
            || state.connecting
            || state.pending.is_some()
            || (!own && state.scan.active())
        {
            Some(NearNo::Connecting)
        } else {
            None
        }
    }

    /// Start this search, change to it, or end it. The same one again goes on.
    pub(crate) fn near_search(&mut self, radio: Option<Radio>) -> Result<(), String> {
        if self.near.search.as_ref().map(|s| s.radio) == radio {
            self.near.asked = Some(Instant::now());
            return Ok(());
        }
        self.near_stop();
        self.near.ended = None;
        let Some(radio) = radio else {
            return Ok(());
        };
        if let Some(no) = self.near_refusal(radio, true) {
            return Err(no.as_str().into());
        }
        match radio {
            Radio::Wifi => {
                self.near.wifi_run = self.wifi_state.heard.as_ref().map_or(0, |h| h.run);
                self.wifi_wake_for_search()?;
            }
            Radio::Bluetooth => {
                self.near.strengths.clear();
                self.near.stop_bluetooth = false;
                self.near_strengths(true)?;
            }
        }
        let now = Instant::now();
        let old = radio == Radio::Bluetooth && self.bt_state.strengths.is_some();
        self.near.asked = Some(now);
        self.near.search = Some(Search {
            radio,
            answered: now,
            next: (radio == Radio::Wifi).then_some(now),
            runs: false,
            settled: now + if old { SETTLES } else { Duration::ZERO },
            news: false,
            given: None,
        });
        Ok(())
    }

    /// What is new since the last call. Ask also while only the light is held: ten seconds without a
    /// call end both.
    pub(crate) fn near_heard(&mut self) -> Option<NearHeard> {
        let now = Instant::now();
        self.near.asked = Some(now);
        let search = self.near.search.as_mut()?;
        if !std::mem::take(&mut search.news) {
            return None;
        }
        search.given = Some(now);
        match search.radio {
            Radio::Wifi => {
                let found = self.wifi_state.heard.as_ref()?.found.as_ref().ok()?;
                Some(NearHeard::Wifi(found.clone()))
            }
            Radio::Bluetooth => Some(NearHeard::Bluetooth(self.bt_state.heard())),
        }
    }

    /// Once: why a search ended that its caller had not ended.
    pub(crate) fn near_search_ended(&mut self) -> Option<NearNo> {
        self.near.ended.take()
    }

    /// Hold the light, or let it go.
    pub(crate) fn near_light(&mut self, on: bool) -> Result<(), NearDark> {
        self.near.light = false;
        self.near.light_ended = None;
        if on {
            if let Some(why) = self.near_dark(Instant::now()) {
                return Err(why);
            }
            self.near.asked = Some(Instant::now());
            self.near.light = true;
        }
        Ok(())
    }

    /// Once: why the light ended by itself.
    pub(crate) fn near_light_ended(&mut self) -> Option<NearDark> {
        self.near.light_ended.take()
    }
}

impl Runtime {
    fn near_dark(&self, now: Instant) -> Option<NearDark> {
        if self.model.screen_off || self.sleep_prepared {
            Some(NearDark::Hidden)
        } else if self.model.platform.battery.level != LowBattery::Normal {
            Some(NearDark::Battery)
        } else {
            let still = now.saturating_duration_since(self.last_activity);
            (still >= LIGHT).then_some(NearDark::Time)
        }
    }

    fn near_forgotten(&self, now: Instant) -> bool {
        let asked = self.near.asked;
        asked.is_none_or(|at| now.saturating_duration_since(at) >= FORGOTTEN)
    }

    /// The screen stays lit although nobody presses anything.
    pub(crate) fn near_holds_light(&self) -> bool {
        self.near.light
    }

    fn near_strengths(&self, on: bool) -> Result<(), String> {
        let service = self.bluetooth.as_ref().ok_or("Bluetooth unavailable")?;
        (service.commands)
            .try_send(bluetooth::Command::Strengths(on))
            .map_err(|_| "Bluetooth busy".into())
    }

    fn near_stop(&mut self) {
        let Some(search) = self.near.search.take() else {
            return;
        };
        match search.radio {
            Radio::Wifi => {
                let _ = self.send_wifi(wifi::Command::Hear(false));
                self.wifi_rest_after_search();
            }
            Radio::Bluetooth => self.near.stop_bluetooth = self.near_strengths(false).is_err(),
        }
    }

    /// The dark ends both at once, before a sleep can come between.
    pub(crate) fn near_in_the_dark(&mut self) {
        let now = Instant::now();
        self.near_tick(now);
        self.wifi_alone_tick(now);
    }

    pub(crate) fn near_tick(&mut self, now: Instant) {
        if self.near.light {
            let forgotten = self.near_forgotten(now).then_some(NearDark::Hidden);
            self.near.light_ended = self.near_dark(now).or(forgotten);
            self.near.light = self.near.light_ended.is_none();
        }
        if self.near.search.is_some() {
            if let Some(no) = self.near_ends(now) {
                self.near_stop();
                self.near.ended = Some(no);
            } else {
                self.near_goes_on(now);
            }
        }
        if self.near.stop_bluetooth && self.near_strengths(false).is_ok() {
            self.near.stop_bluetooth = false;
        }
    }

    fn near_ends(&self, now: Instant) -> Option<NearNo> {
        let search = self.near.search.as_ref()?;
        let since = |at: Instant| now.saturating_duration_since(at);
        let refused = self.near_refusal(search.radio, true);
        if refused.is_some() {
            return refused;
        }
        if self.near_forgotten(now) {
            return Some(NearNo::Hidden);
        }
        let failed = match search.radio {
            Radio::Wifi => {
                let last = self.wifi_state.heard.as_ref();
                since(search.answered) >= BEGINS
                    || last.is_some_and(|h| h.run > self.near.wifi_run && h.found.is_err())
            }
            // The radio service ended it: for something that is over by now.
            Radio::Bluetooth if search.runs && self.bt_state.strengths.is_none() => {
                return Some(NearNo::Connecting);
            }
            Radio::Bluetooth => !search.runs && since(search.answered) >= BEGINS,
        };
        failed.then_some(NearNo::Failed)
    }

    fn near_goes_on(&mut self, now: Instant) {
        let scan = (self.near.search.as_ref())
            .is_some_and(|s| s.next.is_some_and(|at| now >= at) && self.wifi_state.enabled);
        let asked = scan && self.send_wifi(wifi::Command::Hear(true)).is_ok();
        let Some(search) = self.near.search.as_mut() else {
            return;
        };
        if asked {
            search.next = Some(now + WIFI_EVERY);
        }
        match search.radio {
            Radio::Wifi => {
                let new = self.wifi_state.heard.as_ref();
                let Some(new) = new.filter(|h| h.run > self.near.wifi_run) else {
                    return;
                };
                self.near.wifi_run = new.run;
                search.answered = now;
                search.news = new.found.is_ok();
            }
            Radio::Bluetooth => {
                let Some(strengths) = &self.bt_state.strengths else {
                    search.settled = now;
                    return;
                };
                if now < search.settled {
                    return;
                }
                search.runs = true;
                let grown = (search.given).is_some_and(|at| now >= at + BLUETOOTH_EVERY);
                search.news |=
                    *strengths != self.near.strengths || (grown && !strengths.is_empty());
                self.near.strengths.clone_from(strengths);
            }
        }
    }
}
