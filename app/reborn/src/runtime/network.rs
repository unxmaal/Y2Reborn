//! What the rest of the player asks about the network.
use crate::{views::wifi_view, Runtime};
use reborn_ui::WifiStatus;

impl Runtime {
    /// Whether Wi-Fi has a working connection.
    pub(crate) fn wifi_connected(&self) -> bool {
        matches!(wifi_view(&self.wifi_state).status, WifiStatus::Connected(_))
    }

    /// Whether Wi-Fi is on no network at all; one that is being joined is not down.
    pub(crate) fn wifi_down(&self) -> bool {
        wifi_view(&self.wifi_state).status == WifiStatus::Disconnected
    }
}
