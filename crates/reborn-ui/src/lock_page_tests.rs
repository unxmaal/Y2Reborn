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
