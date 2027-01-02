//! Wi-Fi and Bluetooth scans, devices and forgetting.
use crate::*;

/// How long BlueZ may take to remove a device.
const UNPAIRED_WITHIN: Duration = Duration::from_secs(12);

impl Runtime {
    /// One command to the Wi-Fi worker.
    pub(crate) fn send_wifi(&self, command: wifi::Command) -> Result<(), String> {
        self.wifi
            .as_ref()
            .ok_or("Wi-Fi unavailable")?
            .commands
            .try_send(command)
            .map_err(|_| "Wi-Fi busy".into())
    }

    /// `Effect::WifiScan`.
    pub(crate) fn on_wifi_scan(&mut self) -> Result<(), String> {
        if self.ui.wifi.scan.active() {
            return Ok(());
        }
        self.send_wifi(wifi::Command::Scan)?;
        self.ui.wifi.scan = reborn_core::RadioScan::Starting;
        self.ui.wifi.problem = None;
        self.wifi_state.scan = reborn_core::RadioScan::Starting;
        Ok(())
    }

    /// `Effect::BluetoothScan`.
    pub(crate) fn on_bluetooth_scan(&mut self) -> Result<(), String> {
        if self.ui.bluetooth.scan.active() {
            return Ok(());
        }
        self.bluetooth
            .as_ref()
            .ok_or("Bluetooth unavailable")?
            .commands
            .try_send(bluetooth::Command::Scan(true))
            .map_err(|_| "Bluetooth busy")?;
        self.ui.bluetooth.scan = reborn_core::RadioScan::Starting;
        self.ui.bluetooth.problem = None;
        self.bt_state.scan = reborn_core::RadioScan::Starting;
        Ok(())
    }

    /// `Effect::BluetoothDevice`.
    pub(crate) fn on_bluetooth_device(
        &mut self,
        path: String,
        operation: String,
    ) -> Result<(), String> {
        if operation == "output" {
            let address = self
                .bt_state
                .devices
                .iter()
                .find(|d| d.path == path)
                .ok_or("device not found")?
                .address
                .clone();
            self.choose_output(AudioOutput::Bluetooth(address))?;
        } else {
            if operation == "connect" {
                self.listening.output_by_hand = false;
            }
            let cmd = match operation.as_str() {
                "pair" => bluetooth::Command::Pair(path),
                "connect" => bluetooth::Command::Connect(path),
                "disconnect" => bluetooth::Command::Disconnect(path),
                "forget" => bluetooth::Command::Forget(path),
                "auto_on" | "auto_off" => bluetooth::Command::AutoConnect {
                    device: path,
                    on: operation == "auto_on",
                },
                _ => return Err("unsupported Bluetooth action".into()),
            };
            self.bluetooth
                .as_ref()
                .ok_or("Bluetooth unavailable")?
                .commands
                .try_send(cmd)
                .map_err(|_| "Bluetooth busy")?;
        }
        Ok(())
    }

    /// `Effect::ForgetAllWifi`. What became of it is told by `wifi_told`.
    pub(crate) fn on_forget_all_wifi(&mut self) -> Result<(), String> {
        // The supplicant knows its networks only while the radio is on.
        if !self.wifi_state.available {
            return Err("Wi-Fi unavailable".into());
        }
        if !self.wifi_state.enabled {
            return Err(WIFI_ON_FIRST.into());
        }
        self.send_wifi(wifi::Command::ForgetAll)
    }

    /// `Effect::ForgetAllBluetooth`. What became of it is told by `pairings_told`.
    pub(crate) fn on_forget_all_bluetooth(&mut self) -> Result<(), String> {
        let worker = self.bluetooth.as_ref().filter(|_| self.bt_state.available);
        let worker = worker.ok_or("Bluetooth unavailable")?;
        for device in self.bt_state.devices.iter().filter(|d| d.paired) {
            let forget = bluetooth::Command::Forget(device.path.clone());
            // One that is not taken stays on the list, and that is told.
            let _ = worker.commands.try_send(forget);
        }
        self.unpairing = Some(Instant::now());
        self.pairings_told();
        Ok(())
    }

    /// Say what became of the pairings: gone once the list has none, or not after a while.
    pub(crate) fn pairings_told(&mut self) {
        let Some(asked) = self.unpairing else {
            return;
        };
        let gone = self.bt_state.available && !self.bt_state.devices.iter().any(|d| d.paired);
        if gone {
            self.ui.flash("Bluetooth pairings removed");
        } else if asked.elapsed() >= UNPAIRED_WITHIN {
            self.ui.flash("Some pairings remain. Try again.");
        } else {
            return;
        }
        self.unpairing = None;
        self.dirty.mark_render();
    }
}
