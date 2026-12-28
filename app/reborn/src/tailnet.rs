//! Settings → Tailscale: asks the platform while its page is open, and once when Settings opens,
//! which shows the row. Nothing is asked in the dark. Names and addresses go into no log.
use crate::*;
use reborn_core::TailnetRequest;
use reborn_platform::tailnet::{self, Answer, Asker, Request, Told};
use reborn_ui::{SignInAddress, TailnetView, TAILNET_ROW};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Until the next look, while something is on its way and once it is connected.
const SOON: Duration = Duration::from_secs(3);
const LATER: Duration = Duration::from_secs(10);
/// An address that is missing again this long after one was asked for ran out.
const ADDRESS_AGAIN: Duration = Duration::from_secs(30);
/// The code is a reason to stay lit: the listener is busy with their phone.
const LIT: Duration = Duration::from_secs(5 * 60);
/// So many looks in a row without an answer are told.
const MISSES: u8 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Away,
    Settings,
    Page,
}

pub(crate) struct Tailnet {
    pub ask: Asker,
    place: Place,
    asked: Option<(Request, Receiver<Answer>)>,
    /// Pressed while something else was asked: next.
    wanted: Option<TailnetRequest>,
    next: Option<Instant>,
    address_asked: Option<Instant>,
    lit_until: Option<Instant>,
    misses: u8,
}
impl Default for Tailnet {
    fn default() -> Self {
        Self {
            ask: tailnet::ask,
            place: Place::Away,
            asked: None,
            wanted: None,
            next: None,
            address_asked: None,
            lit_until: None,
            misses: 0,
        }
    }
}
impl Tailnet {
    fn send(&mut self, request: Request) {
        self.next = None;
        self.asked = Some((request.clone(), (self.ask)(request)));
    }
    fn answer(&mut self) -> Option<(Request, Answer)> {
        let answer = match self.asked.as_ref()?.1.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("no_answer".into()),
            Ok(answer) => answer,
        };
        let (request, _) = self.asked.take()?;
        Some((request, answer))
    }
}

thread_local! {
    pub(crate) static TAILNET: RefCell<Tailnet> = RefCell::default();
}

/// None for a state this page does not know.
fn view(told: Told) -> Option<TailnetView> {
    Some(match told.state.as_str() {
        "Unavailable" => TailnetView::Hidden,
        "Off" => TailnetView::Off,
        "WaitingForWifi" => TailnetView::NoWifi,
        "Starting" => TailnetView::Starting,
        "NeedsLogin" => TailnetView::SignIn(told.login_url.map(SignInAddress)),
        "NeedsApproval" => TailnetView::Approval,
        "Online" => TailnetView::Online {
            name: told.name.unwrap_or_default(),
            address: told.address.unwrap_or_default(),
            left: told.ends_in.map(|s| s.max(1).saturating_add(59) / 60),
        },
        "SignedOut" if told.network_told == Some(true) => TailnetView::Off,
        "SignedOut" => TailnetView::LeftUntold,
        _ => return None,
    })
}

/// The platform's word for the log; a longer text may name a file or an address.
fn word(why: &str) -> &str {
    let plain = why.len() <= 40 && why.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if plain {
        why
    } else {
        "other"
    }
}

impl Runtime {
    pub(crate) fn tailnet_request(&mut self, request: TailnetRequest) {
        self.tailnet_log(
            Level::Info,
            "tailnet_asked",
            json!({"what": format!("{request:?}")}),
        );
        self.tailnet_show(TailnetView::Working(request));
        TAILNET.with_borrow_mut(|t| {
            t.address_asked = None;
            t.misses = 0;
            t.wanted = Some(request);
        });
        self.tailnet_send();
    }

    /// What was pressed, once nothing else is asked.
    fn tailnet_send(&self) {
        TAILNET.with_borrow_mut(|t| {
            if t.asked.is_some() {
                return;
            }
            let request = match t.wanted.take() {
                None => return,
                Some(TailnetRequest::On(minutes)) => Request::TailnetOn { minutes },
                Some(TailnetRequest::Off) => Request::TailnetOff,
                Some(TailnetRequest::SignOut) => Request::TailnetLogout,
                Some(TailnetRequest::Retry) => Request::TailnetStatus,
            };
            t.send(request);
        });
    }

    pub(crate) fn tailnet_tick(&mut self, now: Instant) {
        let place = match self.model.screen {
            _ if self.model.screen_off => Place::Away,
            Screen::Settings => Place::Settings,
            Screen::Wifi if self.model.navigation.filter == reborn_ui::TAILNET => Place::Page,
            _ => Place::Away,
        };
        TAILNET.with_borrow_mut(|t| {
            if t.place != place {
                t.place = place;
                t.next = (place != Place::Away).then_some(now);
                t.lit_until = None;
            }
        });
        if let Some((request, answer)) = TAILNET.with_borrow_mut(Tailnet::answer) {
            if TAILNET.with_borrow(|t| t.wanted.is_none()) {
                self.tailnet_answered(request, answer, now);
            }
            self.tailnet_send();
        }
        let code = matches!(self.ui.tailnet, TailnetView::SignIn(Some(_)));
        if code && place != Place::Page {
            self.tailnet_show(TailnetView::SignIn(None));
        }
        let lit = TAILNET.with_borrow_mut(|t| {
            if t.asked.is_none() && t.next.is_some_and(|next| next <= now) {
                t.send(Request::TailnetStatus);
            }
            code && place == Place::Page && now < *t.lit_until.get_or_insert(now + LIT)
        });
        if lit {
            self.last_activity = now;
        }
    }

    fn tailnet_answered(&mut self, request: Request, answer: Answer, now: Instant) {
        let look = request == Request::TailnetStatus;
        let hidden = self.ui.tailnet == TailnetView::Hidden;
        let answer = answer.and_then(|told| view(told).ok_or_else(|| "unreadable".into()));
        let view = match answer {
            Ok(view) => {
                TAILNET.with_borrow_mut(|t| t.misses = 0);
                view
            }
            // An older platform does not know the question.
            Err(_) if look && hidden => return,
            Err(why) => {
                let misses = TAILNET.with_borrow_mut(|t| {
                    t.misses = t.misses.saturating_add(1);
                    t.misses
                });
                let working = matches!(self.ui.tailnet, TailnetView::Working(_));
                if look && misses < MISSES && !working {
                    self.ui.tailnet.clone()
                } else {
                    self.tailnet_log(Level::Warn, "tailnet_failed", json!({"why": word(&why)}));
                    TailnetView::Failed(why)
                }
            }
        };
        if hidden && view != TailnetView::Hidden {
            self.tailnet_row_appears();
        }
        let wait = match &view {
            TailnetView::NoWifi
            | TailnetView::Starting
            | TailnetView::SignIn(_)
            | TailnetView::Approval => Some(SOON),
            TailnetView::Online { .. } => Some(LATER),
            _ => None,
        };
        TAILNET.with_borrow_mut(|t| {
            if t.place != Place::Page {
                return;
            }
            t.next = wait.map(|wait| now + wait);
            let ran_out = t.address_asked.is_none_or(|at| now - at > ADDRESS_AGAIN);
            if view == TailnetView::SignIn(None) && ran_out {
                t.address_asked = Some(now);
                t.send(Request::TailnetLogin);
            }
        });
        self.tailnet_show(view);
    }

    /// The focus stays on the row it was on.
    fn tailnet_row_appears(&mut self) {
        let navigation = &mut self.model.navigation;
        if self.model.screen == Screen::Settings && navigation.focus >= TAILNET_ROW {
            navigation.focus += 1;
        }
        for frame in &mut navigation.history {
            if frame.screen == Screen::Settings && frame.focus >= TAILNET_ROW {
                frame.focus += 1;
            }
        }
    }

    fn tailnet_show(&mut self, view: TailnetView) {
        if self.ui.tailnet != view {
            let other = std::mem::discriminant(&self.ui.tailnet) != std::mem::discriminant(&view);
            if other && TAILNET.with_borrow(|t| t.place == Place::Page) {
                self.model.navigation.focus = 0;
            }
            self.ui.tailnet = view;
            self.dirty.mark_render();
        }
    }

    fn tailnet_log(&self, level: Level, event: &str, fields: serde_json::Value) {
        self.log
            .emit(level, "wifi", event, "Tailscale", None, fields);
    }
}
