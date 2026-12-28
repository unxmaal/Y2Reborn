//! The Tailscale page with a stand-in for the platform.
use super::*;
use crate::tailnet::TAILNET;
use reborn_core::TailnetRequest;
use reborn_platform::tailnet::{Answer, Request, Told};
use reborn_ui::{SignInAddress, TailnetView};
use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};

const URL: &str = "https://login.example.com/a/secret0123";

thread_local! {
    static ASKED: RefCell<Vec<(Request, Sender<Answer>)>> = RefCell::default();
}
fn ask(request: Request) -> Receiver<Answer> {
    let (tell, told) = channel();
    ASKED.with_borrow_mut(|asked| asked.push((request, tell)));
    told
}

struct Page {
    p: Player,
    now: Instant,
}
impl Page {
    fn open(name: &str) -> Self {
        let mut page = Self {
            p: quiet_player(name),
            now: Instant::now(),
        };
        TAILNET.with_borrow_mut(|t| {
            *t = Default::default();
            t.ask = ask;
        });
        ASKED.take();
        page.show(true);
        page
    }
    fn show(&mut self, open: bool) {
        let model = &mut self.p.rt.model;
        model.screen = if open { Screen::Wifi } else { Screen::Home };
        model.navigation.filter = if open { reborn_ui::TAILNET } else { "" }.into();
        self.after(0);
    }
    fn after(&mut self, seconds: u64) {
        self.now += Duration::from_secs(seconds);
        self.p.rt.tailnet_tick(self.now);
    }
    /// The one question that waits for an answer.
    fn asked(&self) -> Option<Request> {
        ASKED.with_borrow(|asked| {
            assert!(asked.len() <= 1, "one at a time");
            asked.first().map(|(request, _)| request.clone())
        })
    }
    fn answer(&mut self, answer: Answer) {
        let (_, tell) = ASKED.with_borrow_mut(|asked| asked.remove(0));
        tell.send(answer).unwrap();
        self.after(0);
    }
    fn told(&mut self, state: &str) {
        self.answer(Ok(told(state)));
    }
    fn view(&self) -> &TailnetView {
        &self.p.rt.ui.tailnet
    }
}
fn told(state: &str) -> Told {
    Told {
        state: state.into(),
        ..Told::default()
    }
}
fn with_url() -> Told {
    Told {
        login_url: Some(URL.into()),
        ..told("NeedsLogin")
    }
}
fn code() -> TailnetView {
    TailnetView::SignIn(Some(SignInAddress(URL.into())))
}

#[test]
fn the_longest_address_the_platform_may_send_has_a_code() {
    use reborn_platform::tailnet::ADDRESS_LIMIT;
    assert!(reborn_ui::qr::encode(&vec![b'W'; ADDRESS_LIMIT]).is_some());
    assert!(reborn_ui::qr::encode(&vec![b'W'; ADDRESS_LIMIT + 1]).is_none());
}

#[test]
fn from_off_to_the_code_to_connected_to_off() {
    let mut page = Page::open("tailnet-way");
    assert_eq!(page.asked(), Some(Request::TailnetStatus));
    page.told("Off");
    assert_eq!(page.view(), &TailnetView::Off);
    page.after(600);
    assert_eq!(page.asked(), None, "off changes only by hand");

    page.p.rt.tailnet_request(TailnetRequest::On(Some(60)));
    let asked = Some(Request::TailnetOn { minutes: Some(60) });
    assert_eq!(page.asked(), asked);
    let working = TailnetView::Working(TailnetRequest::On(Some(60)));
    assert_eq!(page.view(), &working);
    page.told("Starting");
    page.after(1);
    assert_eq!(page.asked(), None, "not at once again");
    page.after(3);
    page.told("NeedsLogin");
    assert_eq!(page.view(), &TailnetView::SignIn(None));
    assert_eq!(page.asked(), Some(Request::TailnetLogin));
    page.answer(Ok(with_url()));
    assert_eq!(page.view(), &code());

    page.after(5);
    let online = Told {
        ends_in: Some(3541),
        name: Some("y2.example.ts.net".into()),
        address: Some("100.64.0.2".into()),
        ..told("Online")
    };
    page.answer(Ok(online));
    let online = TailnetView::Online {
        name: "y2.example.ts.net".into(),
        address: "100.64.0.2".into(),
        left: Some(60),
    };
    assert_eq!(page.view(), &online);
    page.p.rt.tailnet_request(TailnetRequest::Off);
    assert_eq!(page.asked(), Some(Request::TailnetOff));
    page.told("Off");
    assert_eq!(page.view(), &TailnetView::Off);
}

/// Other rows are there then: Select must not mean Sign Out where it meant On.
#[test]
fn another_state_starts_on_its_first_row_and_the_same_one_keeps_the_focus() {
    let mut page = Page::open("tailnet-focus");
    let online = |ends_in| Told {
        ends_in: Some(ends_in),
        ..told("Online")
    };
    page.p.rt.model.navigation.focus = 1;
    page.answer(Ok(online(3000)));
    assert_eq!(page.p.rt.model.navigation.focus, 0);
    page.p.rt.model.navigation.focus = 2;
    page.after(60);
    page.answer(Ok(online(2940)));
    assert_eq!(page.p.rt.model.navigation.focus, 2);
}

#[test]
fn a_closed_page_or_a_dark_screen_asks_nothing_and_keeps_no_address() {
    let mut page = Page::open("tailnet-closed");
    page.answer(Ok(with_url()));
    assert_eq!(page.view(), &code());
    page.show(false);
    assert_eq!(page.view(), &TailnetView::SignIn(None));
    page.after(3600);
    assert_eq!(page.asked(), None);
    page.show(true);
    assert_eq!(page.asked(), Some(Request::TailnetStatus));
    page.p.rt.model.screen_off = true;
    // Answered in the dark: the address is not kept.
    page.answer(Ok(with_url()));
    assert_eq!(page.view(), &TailnetView::SignIn(None));
    page.after(3600);
    assert_eq!(page.asked(), None);
}

#[test]
fn settings_asks_once_and_the_focus_stays_on_its_row() {
    let mut page = Page::open("tailnet-row");
    page.show(false);
    page.told("Unavailable");
    page.p.rt.model.screen = Screen::Settings;
    page.p.rt.model.navigation.focus = 5;
    page.after(0);
    page.told("Off");
    assert_eq!(page.view(), &TailnetView::Off);
    assert_eq!(page.p.rt.model.navigation.focus, 6);
    page.after(600);
    assert_eq!(page.asked(), None);
}

#[test]
fn an_older_platform_shows_no_row() {
    let mut page = Page::open("tailnet-old");
    page.answer(Err("invalid_request".into()));
    assert_eq!(page.view(), &TailnetView::Hidden);
}

#[test]
fn a_press_during_a_look_is_done_after_it() {
    let mut page = Page::open("tailnet-press");
    page.p.rt.tailnet_request(TailnetRequest::Off);
    let working = TailnetView::Working(TailnetRequest::Off);
    page.answer(Ok(with_url()));
    assert_eq!(page.view(), &working, "the old look's answer is not shown");
    assert_eq!(page.asked(), Some(Request::TailnetOff));
    page.answer(Err("tailnet_still_running".into()));
    let failed = TailnetView::Failed("tailnet_still_running".into());
    assert_eq!(page.view(), &failed);
    page.after(600);
    assert_eq!(page.asked(), None);
    page.p.rt.tailnet_request(TailnetRequest::Retry);
    assert_eq!(page.asked(), Some(Request::TailnetStatus));
}

#[test]
fn a_busy_look_is_tried_again_and_a_silent_platform_is_told() {
    let mut page = Page::open("tailnet-busy");
    page.told("Starting");
    for _ in 0..2 {
        page.after(5);
        page.answer(Err("busy".into()));
        assert_eq!(page.view(), &TailnetView::Starting);
    }
    page.after(5);
    page.answer(Err("busy".into()));
    assert_eq!(page.view(), &TailnetView::Failed("busy".into()));
}

#[test]
fn an_address_that_ran_out_is_fetched_again_and_not_at_once() {
    let mut page = Page::open("tailnet-again");
    page.told("NeedsLogin");
    page.answer(Ok(with_url()));
    page.after(5);
    page.told("NeedsLogin");
    assert_eq!(page.asked(), None);
    page.after(31);
    page.told("NeedsLogin");
    assert_eq!(page.asked(), Some(Request::TailnetLogin));
}

#[test]
fn a_sign_out_the_network_missed_is_told() {
    let mut page = Page::open("tailnet-out");
    page.told("Starting");
    for (heard, view) in [(false, TailnetView::LeftUntold), (true, TailnetView::Off)] {
        page.p.rt.tailnet_request(TailnetRequest::SignOut);
        assert_eq!(page.asked(), Some(Request::TailnetLogout));
        let network_told = Some(heard);
        page.answer(Ok(Told {
            network_told,
            ..told("SignedOut")
        }));
        assert_eq!(page.view(), &view);
    }
}

#[test]
fn the_code_keeps_the_screen_lit_for_five_minutes_and_reaches_no_log() {
    let mut page = Page::open("tailnet-lit");
    page.answer(Ok(with_url()));
    for _ in 0..70 {
        page.after(5);
        if page.asked().is_some() {
            page.answer(Ok(with_url()));
        }
    }
    let lit = page.now.duration_since(page.p.rt.last_activity);
    assert!((40..=70).contains(&lit.as_secs()), "{lit:?}");
    page.p.rt.tailnet_request(TailnetRequest::On(None));
    page.answer(Err(format!("refused {URL}")));
    let logs = serde_json::to_string(&page.p.rt.log.events(1000, None, None, None)).unwrap();
    assert!(logs.contains("tailnet_failed"), "the log is there: {logs}");
    assert!(!logs.contains("secret0123"));
}
