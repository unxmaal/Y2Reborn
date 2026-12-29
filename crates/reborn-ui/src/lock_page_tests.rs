use super::*;
use crate::skin::{tests::shipped as skins, Skin};

const PAST: Duration = Duration::from_secs(5);

fn player(dark: bool) -> (Ui, AppModel) {
    let m = AppModel {
        screen_off: dark,
        ..Default::default()
    };
    (Ui::default(), m)
}

#[test]
fn three_presses_lock_and_leave_the_screen_as_it_was() {
    for lit in [true, false] {
        let (mut ui, mut m) = player(!lit);
        let effect = ui.model_action(&mut m, Action::PowerTriple(lit));
        assert!(ui.locked);
        assert_eq!(ui.lock_page_shows(), lit);
        let back = if lit {
            Effect::ScreenWake
        } else {
            Effect::ScreenSleep
        };
        assert_eq!(effect, back);
        // The same lifts it, and the screen stays lit after it.
        let effect = ui.model_action(&mut m, Action::PowerTriple(lit));
        assert_eq!(effect, Effect::ScreenWake);
        assert!(!ui.locked && ui.lock_page.is_none() && !ui.lock_glance_over());
        assert_eq!(ui.notice, "Unlocked");
    }
}

#[test]
fn a_lock_set_with_the_menu_open_closes_it() {
    let (mut ui, mut m) = player(false);
    m.navigation.modal = Some(Modal::QuickMenu);
    ui.model_action(&mut m, Action::PowerTriple(true));
    assert!(ui.locked && m.navigation.modal.is_none());
}

#[test]
fn a_locked_press_of_power_shows_the_lock_and_the_dark_returns() {
    let (mut ui, mut m) = player(true);
    ui.locked = true;
    assert_eq!(
        ui.model_action(&mut m, Action::ScreenWake),
        Effect::ScreenWake
    );
    m.screen_off = false;
    assert!(ui.lock_page_shows() && !ui.lock_glance_over());
    ui.lock_page = ui.lock_page.map(|t| t - PAST);
    // While Power is held the ring stays.
    ui.power_hold = Some(Instant::now());
    assert!(!ui.lock_glance_over());
    ui.power_hold = None;
    assert!(ui.lock_glance_over() && !ui.lock_glance_over(), "once");
    // On a lit screen it goes away and the screen stays for its usual time.
    assert_eq!(
        ui.model_action(&mut m, Action::PowerShort),
        Effect::ScreenWake
    );
    ui.lock_page = ui.lock_page.map(|t| t - PAST);
    assert!(!ui.lock_page_shows() && !ui.lock_glance_over());
}

#[test]
fn a_timer_that_rings_during_a_look_at_the_lock_keeps_the_screen_lit() {
    let (mut ui, m) = player(true);
    ui.locked = true;
    ui.show_lock_glance();
    ui.show_timer_over("5 min".into());
    assert!(!ui.lock_page_shows() && !ui.lock_glance_over());
    ui.close_timer_alert(&m);
    ui.lock_page = ui.lock_page.map(|t| t - PAST);
    assert!(!ui.lock_glance_over(), "the usual time from here on");
}

#[test]
fn the_page_under_it_is_drawn_again_when_its_time_is_up() {
    let (mut ui, m) = player(false);
    ui.locked = true;
    ui.show_lock_page();
    assert!(!ui.expire_notice());
    // A timer's alert that ends meanwhile leaves the lock screen, one that lasts longer the page.
    ui.show_timer_over("5 min".into());
    assert!(!ui.lock_page_shows());
    ui.close_timer_alert(&m);
    assert!(ui.lock_page_shows());
    ui.show_timer_over("5 min".into());
    ui.lock_page = ui.lock_page.map(|t| t - PAST);
    assert!(ui.expire_notice(), "nothing asks for a frame");
    assert!(!ui.expire_notice(), "for ever");
    ui.close_timer_alert(&m);
    assert!(!ui.lock_page_shows());
}

#[test]
fn a_look_from_the_dark_shows_no_page_before_the_dark() {
    let (mut ui, _) = player(false);
    ui.locked = true;
    ui.show_lock_glance();
    ui.lock_page = ui.lock_page.map(|t| t - PAST);
    assert!(!ui.expire_notice());
    assert!(ui.lock_glance_over());
    assert!(ui.expire_notice() && ui.lock_page.is_none());
}

#[test]
fn while_the_system_is_replaced_the_lock_can_be_lifted_but_not_set() {
    let (mut ui, mut m) = player(false);
    m.platform.busy = Some(PlatformTask::UpdateApply);
    let effect = ui.model_action(&mut m, Action::PowerTriple(false));
    assert_eq!((effect, ui.locked), (Effect::None, false));
    ui.locked = true;
    ui.model_action(&mut m, Action::PowerTriple(true));
    assert!(!ui.locked);
}

#[test]
fn every_look_shows_a_lock_in_its_bar_while_locked() {
    let mut looks: Vec<(String, Option<Skin>)> = vec![("default".into(), None)];
    looks.extend(skins().into_iter().map(|(name, skin)| (name, Some(skin))));
    for (name, skin) in looks {
        let (mut ui, mut m) = player(false);
        m.screen = Screen::Albums;
        ui.skin = skin.map(Into::into);
        let open = ui.draw(&m, &[], false).len();
        ui.locked = true;
        assert!(ui.draw(&m, &[], false).len() > open, "{name}");
    }
}

#[test]
fn a_skin_with_a_named_bar_gets_its_own_lock_screen_and_only_mosaic_the_blocks() {
    let (mut own, mut blocks) = (0, vec![]);
    for (name, skin) in skins() {
        match crate::lock_page::in_skin(&skin) {
            Some(nodes) => {
                own += 1;
                if crate::lock_page::blocks(&skin, &nodes) {
                    blocks.push(name);
                }
            }
            None => assert_eq!(name, "zune"),
        }
    }
    assert!(own > 20);
    assert_eq!(blocks, ["mosaic"]);
}

/// Lock, Wi-Fi, Bluetooth, USB, charging.
type IconSet = [bool; 5];

/// Cover Flow's title says which of them: "Albums · 188 of 200".
fn albums() -> Vec<Track> {
    let mut tracks = crate::skin::tests::library(200);
    for (i, track) in tracks.iter_mut().enumerate() {
        track.album = format!("Album {i:03}");
        track.album_artist = "Artist".into();
    }
    tracks
}

fn draw_with(
    ui: &mut Ui,
    m: &mut AppModel,
    tracks: &[Track],
    on: IconSet,
) -> Vec<reborn_graphics::Quad> {
    use reborn_core::platform::{ChargingState, UsbTransfer};
    let [lock, wifi, bluetooth, usb, charging] = on;
    ui.locked = lock;
    ui.wifi.powered = wifi;
    ui.wifi.status = crate::WifiStatus::Connected("Home".into());
    ui.bluetooth.powered = bluetooth;
    ui.bluetooth.devices = vec![crate::BluetoothDeviceView {
        connected: true,
        ..Default::default()
    }];
    m.platform.snapshot.usb = match usb {
        true => UsbTransfer::Ready,
        false => UsbTransfer::Disconnected,
    };
    m.platform.battery.charging = match charging {
        true => ChargingState::Charging,
        false => ChargingState::OnBattery,
    };
    let mut quads = ui.draw(m, tracks, false);
    // Cover Flow is Reborn's page: a skin hides its bar under a strip or a picture of its own.
    use reborn_graphics::Tex;
    let strip = |q: &reborn_graphics::Quad| {
        let covers = q.tex == Tex::Solid || q.tex == Tex::Skin && q.h < 60.;
        covers && q.color & 0xFF == 0xFF && (q.x, q.y, q.w) == (0., 0., 480.) && q.h > 20.
    };
    let under = quads.iter().rposition(strip).unwrap_or(0);
    quads.split_off(under)
}

/// The row of icons, and what else has an edge in it or within 2 pixels.
fn icon_row(
    ui: &mut Ui,
    m: &mut AppModel,
    tracks: &[Track],
    on: IconSet,
) -> (f32, f32, Vec<String>) {
    let none = draw_with(ui, m, tracks, [false; 5]);
    let wifi = draw_with(ui, m, tracks, [false, true, false, false, false]);
    let bare = draw_with(ui, m, tracks, [false, false, false, false, on[4]]);
    let all = draw_with(ui, m, tracks, on);
    let first = wifi
        .iter()
        .find(|q| !none.contains(q))
        .expect("an icon in the bar");
    let (size, right) = (first.w, first.x + first.w);
    let level = |y: f32, h: f32| y < first.y + first.h && y + h > first.y;
    // The bolt is in `bare` too, in the first place.
    let icon = |q: &reborn_graphics::Quad| {
        !bare.contains(q) || !none.contains(q) && (q.x - first.x).abs() < 2. && q.w <= size + 2.
    };
    let row = all.iter().filter(|q| level(q.y, q.h) && icon(q));
    let left = row.map(|q| q.x).fold(right, f32::min);
    let mut near = vec![];
    for q in &all {
        if !level(q.y, q.h) || q.color & 0xFF == 0 || icon(q) {
            continue;
        }
        for x in [q.x, q.x + q.w] {
            // Two parts of one picture or pattern meet there.
            let seam = all
                .iter()
                .any(|o| (o.y, o.h) == (q.y, q.h) && [o.x, o.x + o.w].contains(&x) && o.x != q.x);
            if x > left - 2. && x < right + 2. && !seam {
                near.push(format!("{x} of {}x{}", q.w, q.h));
            }
        }
    }
    (left, right, near)
}

#[test]
fn the_icons_in_the_bar_stand_clear_of_everything_in_every_look() {
    let (tracks, mut wrong) = (albums(), vec![]);
    use reborn_core::PlaybackState;
    for (name, skin) in skins() {
        let (mut ui, mut m) = player(false);
        ui.skin = Some(skin.into());
        m.platform.battery.percent = Some(100);
        m.settings.time_zone = "America/New_York".into();
        let long = "album:Artist\u{1f}The Rise and Fall of Ziggy Stardust and the Spiders";
        // 12:58 PM, the widest; and no clock.
        for clock in [1_798_567_080, 0] {
            ui.clock_fixed = Some(clock);
            ui.clock_cache.take();
            for (screen, filter) in [
                (Screen::Albums, ""),
                (Screen::Album, long),
                (Screen::NowPlaying, ""),
            ] {
                m.screen = screen;
                m.navigation.filter = filter.into();
                m.navigation.focus = if screen == Screen::Albums { 187 } else { 0 };
                for playback in [PlaybackState::Stopped, PlaybackState::Playing] {
                    m.playback = playback;
                    let mut sets = vec![[true; 5]];
                    sets.extend((0..5).map(|n| std::array::from_fn(|i| i == n)));
                    for on in sets {
                        let (_, _, near) = icon_row(&mut ui, &mut m, &tracks, on);
                        if !near.is_empty() {
                            let clock = clock > 0;
                            wrong.push(format!(
                                "{name} {screen:?} {playback:?} {clock} {on:?}: {near:?}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn mosaics_icons_are_as_far_from_their_frame_as_the_battery() {
    let (_, skin) = skins().into_iter().find(|(n, _)| n == "mosaic").unwrap();
    let (mut ui, mut m) = player(false);
    ui.skin = Some(skin.into());
    m.screen = Screen::Albums;
    m.platform.battery.percent = Some(100);
    let (left, right, _) = icon_row(&mut ui, &mut m, &[], [true; 5]);
    let all = draw_with(&mut ui, &mut m, &[], [true; 5]);
    // The box's inside, the last one drawn around the battery's place.
    let around = |q: &&reborn_graphics::Quad| q.x < right && q.x + q.w > right + 30. && q.y < 20.;
    let inside = all.iter().rfind(around).unwrap();
    let end = inside.x + inside.w;
    let percent = all
        .iter()
        .filter(|q| q.x > right && q.x + q.w < end && q.y < 40.);
    let last = percent.map(|q| q.x + q.w).fold(0., f32::max);
    assert!(last > right, "the number is there");
    assert!(left - inside.x >= end - last, "{left} {inside:?} {last}");
}
