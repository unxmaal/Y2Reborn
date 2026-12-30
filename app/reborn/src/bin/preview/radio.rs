//! Radio and Wi-Fi Share fixtures of the preview renderer: the internet stations of its lists, the
//! FM pages and the share page.
use super::Setup;
use reborn_core::{AppModel, Screen};

/// Three stations of the directory, as the lists show them.
pub fn stations() -> Vec<reborn_core::RadioStation> {
    vec![
        reborn_core::RadioStation {
            uuid: "a".into(),
            name: "Radio Swiss Jazz".into(),
            url: "http://a/".into(),
            country: "Switzerland".into(),
            codec: "MP3".into(),
            bitrate: 128,
            tags: "jazz,smooth jazz,swiss".into(),
            favicon: "http://a/logo.png".into(),
            homepage: "https://www.radioswissjazz.ch".into(),
            language: "german,english".into(),
            countrycode: "CH".into(),
            votes: 4210,
            clicks: 2380,
        },
        reborn_core::RadioStation {
            uuid: "b".into(),
            name: "FIP".into(),
            url: "http://b/".into(),
            country: "France".into(),
            codec: "AAC".into(),
            bitrate: 192,
            tags: "eclectic,jazz,world music".into(),
            favicon: "http://b/logo.png".into(),
            homepage: "https://www.radiofrance.fr/fip".into(),
            language: "french".into(),
            countrycode: "FR".into(),
            votes: 9120,
            clicks: 5021,
        },
        reborn_core::RadioStation {
            uuid: "c".into(),
            name: "SomaFM Groove Salad".into(),
            url: "http://c/".into(),
            country: "USA".into(),
            codec: "MP3".into(),
            bitrate: 128,
            tags: "ambient,chillout".into(),
            favicon: String::new(),
            homepage: "https://somafm.com".into(),
            language: "english".into(),
            countrycode: "US".into(),
            votes: 15400,
            clicks: 3900,
        },
        reborn_core::RadioStation {
            uuid: "d".into(),
            name: "BBC World Service".into(),
            url: "http://d/".into(),
            country: "UK".into(),
            codec: "MP3".into(),
            bitrate: 56,
            tags: "news".into(),
            favicon: String::new(),
            homepage: "https://www.bbc.co.uk/worldservice".into(),
            language: "english".into(),
            countrycode: "GB".into(),
            votes: 7300,
            clicks: 8800,
        },
    ]
}

fn case(
    name: &'static str,
    model: AppModel,
    setup: impl Fn(&mut reborn_ui::Ui, &mut AppModel) + 'static,
) -> (&'static str, AppModel, Setup) {
    (name, model, Box::new(setup))
}

/// Radio's two kinds, the internet stations' menu below them, FM's pages, and the Wi-Fi Share
/// pages after them.
pub fn fm_cases(at: fn(Screen, &str) -> AppModel) -> Vec<(&'static str, AppModel, Setup)> {
    let mut cases = fm_pages(at);
    cases.extend(share_cases(at));
    cases.extend(sync_cases(at));
    cases
}

fn fm_pages(at: fn(Screen, &str) -> AppModel) -> Vec<(&'static str, AppModel, Setup)> {
    use reborn_core::RadioRequest::Fm;
    use reborn_ui::FmView;
    let fm = "FM Radio";
    vec![
        case("67-radio-with-fm", at(Screen::Radio, ""), |ui, _| {
            ui.radio.online = true;
            ui.radio.fm = FmView::Ready { stations: 4 };
        }),
        case(
            "67b-radio-internet",
            at(Screen::Radio, reborn_ui::RADIO_INTERNET),
            |ui, _| {
                ui.radio.online = true;
                ui.radio.fm = FmView::Ready { stations: 4 };
                ui.radio.favorites = vec!["a".into(), "b".into()];
            },
        ),
        case("68-fm-stations", at(Screen::RadioStations, fm), |ui, m| {
            ui.radio.fm = FmView::Ready { stations: 4 };
            ui.radio.last_request = Some(Fm);
            let found = [88_300, 94_300, 100_600, 104_000];
            let stations = found.map(reborn_platform::fm::station).to_vec();
            ui.radio.set_stations_in_order(stations);
            m.navigation.focus = 1;
        }),
        case(
            "68b-fm-searching",
            at(Screen::RadioStations, fm),
            |ui, _| {
                ui.radio.fm = FmView::Scanning { progress: 40 };
                ui.radio.last_request = Some(Fm);
            },
        ),
        case(
            "68c-fm-nothing-found",
            at(Screen::RadioStations, fm),
            |ui, _| {
                ui.radio.fm = FmView::Ready { stations: 0 };
                ui.radio.last_request = Some(Fm);
            },
        ),
    ]
}

/// Settings → Library with its Wi-Fi Share row, and the share page running and without Wi-Fi.
fn share_cases(at: fn(Screen, &str) -> AppModel) -> Vec<(&'static str, AppModel, Setup)> {
    let page = || at(Screen::SettingsLibrary, reborn_ui::SHARE);
    vec![
        case("69-library", at(Screen::SettingsLibrary, ""), |_, m| {
            m.navigation.focus = 2;
        }),
        case("69b-wifi-share", page(), |ui, _| {
            ui.share.address = "http://192.168.1.23".into();
            ui.share.code = "482913".into();
            ui.share.received = 12;
        }),
        case("69c-wifi-share-no-wifi", page(), |ui, _| {
            ui.wifi.status = reborn_ui::WifiStatus::Disconnected;
        }),
    ]
}

/// Settings with the Tailscale row, and its page in each of its states.
pub fn tailnet_cases(at: fn(Screen, &str) -> AppModel) -> Vec<(&'static str, AppModel, Setup)> {
    use reborn_core::{ConfirmAction, Modal, TailnetRequest};
    use reborn_ui::{SignInAddress, TailnetView};
    fn online(left: Option<i64>) -> TailnetView {
        TailnetView::Online {
            name: "y2.tail12345.ts.net".into(),
            address: "100.101.102.103".into(),
            left,
        }
    }
    fn sign_in(url: &str) -> TailnetView {
        TailnetView::SignIn(Some(SignInAddress(url.into())))
    }
    let page = || at(Screen::Wifi, reborn_ui::TAILNET);
    vec![
        case(
            "69k-settings-tailscale",
            at(Screen::Settings, ""),
            |ui, m| {
                ui.tailnet = TailnetView::Off;
                m.navigation.focus = reborn_ui::TAILNET_ROW;
            },
        ),
        case("69l-tailscale-off", page(), |ui, _| {
            ui.tailnet = TailnetView::Off
        }),
        case("69m-tailscale-switching-on", page(), |ui, _| {
            ui.tailnet = TailnetView::Working(TailnetRequest::On(None))
        }),
        case("69n-tailscale-no-wifi", page(), |ui, _| {
            ui.tailnet = TailnetView::NoWifi
        }),
        case("69o-tailscale-starting", page(), |ui, _| {
            ui.tailnet = TailnetView::Starting
        }),
        case("69p-tailscale-code", page(), |ui, _| {
            ui.tailnet = sign_in("https://login.tailscale.com/a/0123456789abcdef")
        }),
        case("69pa-tailscale-short-code", page(), |ui, _| {
            ui.tailnet = sign_in("https://login.tailscale.com/a/0123456789ab")
        }),
        case("69q-tailscale-longest-code", page(), |ui, _| {
            let long = format!("https://a.example.com/register/{}", "Wm0aQk".repeat(31));
            ui.tailnet = sign_in(&long[..reborn_platform::tailnet::ADDRESS_LIMIT])
        }),
        case("69r-tailscale-approval", page(), |ui, _| {
            ui.tailnet = TailnetView::Approval
        }),
        case("69s-tailscale-connected-hour", page(), |ui, _| {
            ui.tailnet = online(Some(42))
        }),
        case("69t-tailscale-connected", page(), |ui, _| {
            ui.tailnet = online(None)
        }),
        case("69u-tailscale-sign-out", page(), |ui, m| {
            ui.tailnet = online(None);
            m.navigation.modal = Some(Modal::Confirm(ConfirmAction::SignOutTailnet));
        }),
        case("69v-tailscale-left-untold", page(), |ui, _| {
            ui.tailnet = TailnetView::LeftUntold
        }),
        case("69w-tailscale-failed", page(), |ui, _| {
            ui.tailnet = TailnetView::Failed("no_login_address".into())
        }),
    ]
}

/// Settings → Library → Sync Music in each of its states.
fn sync_cases(at: fn(Screen, &str) -> AppModel) -> Vec<(&'static str, AppModel, Setup)> {
    use reborn_ui::{SyncDone, SyncStep, SyncView};
    let page = || at(Screen::SettingsLibrary, reborn_ui::SYNC);
    vec![
        case(
            "69d-library-sync",
            at(Screen::SettingsLibrary, ""),
            |ui, m| {
                ui.sync = SyncView::Ready { last: None };
                m.navigation.focus = 0;
            },
        ),
        case("69m-home-menu-sync", at(Screen::HomeMenu, ""), |_, m| {
            m.sync_paired = true;
            m.settings.pin_home("sync_music", true);
            m.navigation.focus = m.settings.home_places().len() - 1;
        }),
        case("69n-home-sync", at(Screen::Home, ""), |_, m| {
            m.sync_paired = true;
            m.settings.pin_home("sync_music", true);
            m.navigation.focus = 5;
        }),
        case("69e-sync-ready", page(), |ui, _| {
            let last = Some("3 hours ago".into());
            ui.sync = SyncView::Ready { last };
        }),
        case("69q-sync-comparing", page(), |ui, _| {
            ui.sync = SyncView::Working(SyncStep::Comparing {
                done: 450,
                of: 14_000,
            });
        }),
        case("69f-sync-copying", page(), |ui, _| {
            ui.sync = SyncView::Working(SyncStep::Copying {
                done: 412,
                of: 1264,
                bytes: 3_100_000_000,
            });
        }),
        case("69g-sync-many-removals", page(), |ui, _| {
            ui.sync = SyncView::ManyRemovals { count: 40, of: 60 };
        }),
        case("69h-sync-new-card", page(), |ui, _| {
            ui.sync = SyncView::NewCard;
        }),
        case("69i-sync-done", page(), |ui, _| {
            ui.sync = SyncView::Done(SyncDone {
                added: 12,
                removed: 3,
                kept: 1,
                deferred: 1,
                stale: false,
                scanning: true,
                photos: (3, 0),
                ..SyncDone::default()
            });
        }),
        case("69o-sync-photos", page(), |ui, _| {
            ui.sync = SyncView::Working(SyncStep::Photos { done: 3, of: 52 });
        }),
        case("69p-sync-looking", page(), |ui, _| {
            ui.sync = SyncView::Working(SyncStep::Finishing { photos: true });
        }),
        case("69j-sync-no-space", page(), |ui, _| {
            ui.sync = SyncView::Failed {
                why: "no_space".into(),
                numbers: [9_300_000_000, 1_200_000_000],
            };
        }),
    ]
}
