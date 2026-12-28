use super::*;
use reborn_core::{Action, ConfirmAction, Effect, Modal, TailnetRequest};

fn on_page(view: TailnetView) -> (Ui, AppModel) {
    let mut m = AppModel {
        screen: Screen::Wifi,
        ..Default::default()
    };
    m.navigation.filter = crate::TAILNET.into();
    let ui = Ui {
        tailnet: view,
        ..Ui::default()
    };
    (ui, m)
}
fn select(ui: &mut Ui, m: &mut AppModel, key: &str) -> Effect {
    let rows = ui.rows(m, &[]);
    let found = rows.iter().position(|row| row.key == key);
    m.navigation.focus = found.unwrap_or_else(|| panic!("no {key} in {rows:?}"));
    ui.model_action(m, Action::Select)
}
fn keys(view: TailnetView) -> Vec<String> {
    let (ui, m) = on_page(view);
    ui.rows(&m, &[]).into_iter().map(|row| row.key).collect()
}
fn sign_in(url: &str) -> TailnetView {
    TailnetView::SignIn(Some(SignInAddress(url.into())))
}
fn online(left: Option<i64>) -> TailnetView {
    TailnetView::Online {
        name: "y2.example.ts.net".into(),
        address: "100.64.0.2".into(),
        left,
    }
}

#[test]
fn the_row_is_there_only_where_the_platform_offers_it() {
    let mut ui = Ui::default();
    let mut m = AppModel {
        screen: Screen::Settings,
        ..Default::default()
    };
    let row = |ui: &Ui, m: &AppModel| ui.rows(m, &[]).into_iter().find(|r| r.key == "tailnet");
    assert!(row(&ui, &m).is_none());
    for (view, says) in [
        (TailnetView::Off, "Off"),
        (sign_in("https://a.example/x"), "Sign in"),
        (TailnetView::NoWifi, "Waiting for Wi-Fi"),
        (online(None), "Connected"),
        (TailnetView::Working(TailnetRequest::Off), "Switching off…"),
    ] {
        ui.tailnet = view;
        assert_eq!(row(&ui, &m).map(|r| r.secondary).as_deref(), Some(says));
    }
    assert_eq!(ui.rows(&m, &[])[crate::TAILNET_ROW].key, "tailnet");
    assert_eq!(select(&mut ui, &mut m, "tailnet"), Effect::None);
    assert_eq!(m.screen, Screen::Wifi);
    assert_eq!(m.navigation.filter, crate::TAILNET);
    assert_eq!(
        crate::screens::title_for(&m, m.screen, crate::TAILNET),
        "Tailscale"
    );
}

#[test]
fn it_is_switched_on_for_an_hour_or_until_switched_off() {
    let (mut ui, mut m) = on_page(TailnetView::Off);
    for (key, request) in [
        ("tailnet_hour", TailnetRequest::On(Some(60))),
        ("tailnet_on", TailnetRequest::On(None)),
    ] {
        assert_eq!(select(&mut ui, &mut m, key), Effect::Tailnet(request));
    }
    // Before it is on, the page says who can then reach the player.
    let hero = page(&ui).hero.unwrap();
    assert!(hero.body.contains("other devices"), "{}", hero.body);
}

#[test]
fn it_can_be_switched_off_in_every_state_that_is_on() {
    for view in [
        TailnetView::NoWifi,
        TailnetView::Starting,
        TailnetView::SignIn(None),
        sign_in("https://a.example/x"),
        TailnetView::Approval,
        online(None),
        online(Some(5)),
    ] {
        let (mut ui, mut m) = on_page(view);
        let off = Effect::Tailnet(TailnetRequest::Off);
        assert_eq!(select(&mut ui, &mut m, "tailnet_off"), off);
    }
    assert!(keys(TailnetView::Working(TailnetRequest::Off)).is_empty());
}

#[test]
fn connected_shows_name_address_and_who_can_reach_it() {
    let facts = |left| {
        let (ui, _) = on_page(online(left));
        let page = page(&ui);
        assert!(page.status.unwrap().contains("can reach this player"));
        page.facts.into_iter().map(|(_, v)| v).collect::<Vec<_>>()
    };
    let until = "Until switched off";
    assert_eq!(facts(None), ["y2.example.ts.net", "100.64.0.2", until]);
    assert_eq!(facts(Some(1))[2], "1 more minute");
    assert_eq!(facts(Some(42))[2], "42 more minutes");
    assert!(keys(online(Some(1))).contains(&"tailnet_on".into()));
    assert!(!keys(online(None)).contains(&"tailnet_on".into()));
}

#[test]
fn signing_out_asks_first() {
    let (mut ui, mut m) = on_page(online(None));
    let key = "confirm:tailnet_sign_out";
    assert_eq!(select(&mut ui, &mut m, key), Effect::None);
    let question = Some(Modal::Confirm(ConfirmAction::SignOutTailnet));
    assert_eq!(m.navigation.modal, question);
    m.navigation.modal_focus = 0;
    assert_eq!(ui.model_action(&mut m, Action::Select), Effect::None);
    assert_eq!(m.navigation.modal, None, "Cancel comes first");
    select(&mut ui, &mut m, key);
    m.navigation.modal_focus = 1;
    let out = Effect::Tailnet(TailnetRequest::SignOut);
    assert_eq!(ui.model_action(&mut m, Action::Select), out);
}

#[test]
fn every_refusal_has_its_own_plain_words() {
    let words = [
        "tailnet_not_installed",
        "tailnet_not_started",
        "tailnet_still_running",
        "tailnet_not_running",
        "no_login_address",
        "no_usable_address",
        "[Errno 28] No space left on device: '/data/x'",
    ];
    let mut said = std::collections::BTreeSet::new();
    for word in words {
        let (ui, _) = on_page(TailnetView::Failed(word.into()));
        let page = page(&ui);
        let hero = page.hero.unwrap();
        let text = format!("{} {}", hero.title, hero.body);
        assert!(!text.contains(['_', '[', '/']), "{text}");
        assert_eq!(page.rows[0].key, "tailnet_retry");
        said.insert(text);
    }
    assert_eq!(said.len(), words.len());
}

#[test]
fn the_sign_in_address_is_drawn_as_a_code_and_as_text_and_printed_nowhere() {
    let long = format!(
        "https://headscale.example.com/register/{}",
        "Wm0aQk".repeat(29)
    );
    let long = &long[..213];
    for url in ["https://login.tailscale.com/a/0123456789abcdef", long] {
        drawn_whole(url);
    }
}
fn drawn_whole(url: &str) {
    let (ui, m) = on_page(sign_in(url));
    assert_eq!(address(&ui, &m).map(|a| a.0.as_str()), Some(url));
    let drawn = crate::tests::drawn_text(&ui.draw(&m, &[], true));
    let drawn: String = drawn.split_whitespace().collect();
    assert!(drawn.contains(url), "{url} to its end: {drawn}");
    assert!(!format!("{:?}", ui.tailnet).contains("://"));
    // Not on another page of the same screen.
    let wifi = AppModel {
        screen: Screen::Wifi,
        ..Default::default()
    };
    assert_eq!(address(&ui, &wifi), None);
}
