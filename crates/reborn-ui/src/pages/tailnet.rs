//! Settings → Tailscale: the player in the owner's own network.
use super::*;
use crate::{SignInAddress, TailnetView};
use reborn_core::TailnetRequest;

/// The state on its row in Settings; none where there is no such row.
pub(super) fn summary(ui: &Ui) -> Option<&'static str> {
    Some(match &ui.tailnet {
        TailnetView::Hidden => return None,
        TailnetView::Off | TailnetView::LeftUntold => "Off",
        TailnetView::Working(TailnetRequest::Off | TailnetRequest::SignOut) => "Switching off…",
        TailnetView::Working(_) | TailnetView::Starting => "Connecting…",
        TailnetView::NoWifi => "Waiting for Wi-Fi",
        TailnetView::SignIn(_) => "Sign in",
        TailnetView::Approval => "Waiting for approval",
        TailnetView::Online { .. } => "Connected",
        TailnetView::Failed(_) => "Problem",
    })
}

/// The address whose code the open page shows.
pub(crate) fn address<'a>(ui: &'a Ui, m: &AppModel) -> Option<&'a SignInAddress> {
    match &ui.tailnet {
        TailnetView::SignIn(Some(address))
            if m.screen == Screen::Wifi && m.navigation.filter == crate::TAILNET =>
        {
            Some(address)
        }
        _ => None,
    }
}

/// The title of the page with the code.
pub(crate) const SCAN: &str = "Scan to Sign In";

/// `why` is the platform's word.
fn failure(why: &str) -> (&'static str, &'static str) {
    match why {
        "tailnet_not_installed" => ("Not Available", "This system comes without Tailscale."),
        "tailnet_not_started" => ("Couldn't Switch On", "Tailscale did not start. Try again."),
        "tailnet_still_running" => (
            "Still Switching Off",
            "Tailscale takes longer than usual to end. Look again in a moment.",
        ),
        "tailnet_not_running" => (
            "Not Ready Yet",
            "Tailscale was not ready for the sign-in. Try again in a moment.",
        ),
        "no_usable_address" => (
            "No Sign-In Code",
            "Your network's sign-in address cannot be shown here.",
        ),
        "no_login_address" => (
            "No Sign-In Code",
            "Tailscale could not be reached. Check that this Wi-Fi has internet.",
        ),
        _ => (
            "Tailscale Problem",
            "Something went wrong. Try again in a moment.",
        ),
    }
}

pub(super) fn page(ui: &Ui) -> Page {
    let off = || row("Switch Off", "tailnet_off", "");
    match &ui.tailnet {
        TailnetView::Hidden => Page::hero("Tailscale", "Not available on this player."),
        TailnetView::Off => Page::hero(
            "Tailscale Is Off",
            "It joins this player to your own private network. \
             Your other devices there can then reach it.",
        )
        .with_rows(vec![
            row("On for One Hour", "tailnet_hour", ""),
            row("On Until Switched Off", "tailnet_on", ""),
        ]),
        TailnetView::Working(request) => Page::hero(
            match request {
                TailnetRequest::On(_) => "Switching On…",
                TailnetRequest::Off => "Switching Off…",
                TailnetRequest::SignOut => "Signing Out…",
                TailnetRequest::Retry => "Looking Again…",
            },
            "One moment.",
        ),
        TailnetView::NoWifi => Page::hero(
            "No Wi-Fi",
            "Tailscale is on. It connects as soon as the player has Wi-Fi.",
        )
        .with_rows(vec![row("Connect to Wi-Fi", "radio_wifi", ""), off()]),
        TailnetView::Starting => {
            Page::hero("Connecting…", "This can take a minute.").with_rows(vec![off()])
        }
        TailnetView::SignIn(None) => {
            Page::hero("Getting the Sign-In Code…", "One moment.").with_rows(vec![off()])
        }
        TailnetView::SignIn(Some(_)) => Page::hero(
            SCAN,
            "Open the code with your phone's camera. This page continues by itself.",
        )
        .with_rows(vec![off()]),
        TailnetView::Approval => Page::hero(
            "Waiting for Approval",
            "Allow this player in the Tailscale settings of your network.",
        )
        .with_rows(vec![off()]),
        TailnetView::Online {
            name,
            address,
            left,
        } => {
            let time = match left {
                None => "Until switched off".to_owned(),
                Some(1) => "1 more minute".to_owned(),
                Some(minutes) => format!("{minutes} more minutes"),
            };
            let mut rows = vec![off()];
            if left.is_some() {
                rows.push(row("Stay On Until Switched Off", "tailnet_on", ""));
            }
            rows.push(row("Sign Out", "confirm:tailnet_sign_out", ""));
            let mut page = Page::rows(rows)
                .fact("Name", name)
                .fact("Address", address)
                .fact("On", time);
            page.status = Some("Your other devices in this network can reach this player.".into());
            page
        }
        TailnetView::LeftUntold => Page::hero(
            "Signed Out",
            "Tailscale could not be told. Remove this player in the settings of your network too.",
        )
        .with_rows(vec![row("On Until Switched Off", "tailnet_on", "")]),
        TailnetView::Failed(why) => {
            let (title, body) = failure(why);
            Page::hero(title, body).with_rows(vec![row("Try Again", "tailnet_retry", "")])
        }
    }
}

#[cfg(test)]
#[path = "tailnet_tests.rs"]
mod tests;
