//! The JK BMS chosen on the page (or built in), and the one start that
//! keeps Bluetooth to look for one.

use esp_idf_svc::nvs::{EspNvs, NvsDefault};
use power_core::settings::Battery;
use std::sync::PoisonError;

use super::{read, Settings};

const BATTERY: &str = "bms";
const BLUETOOTH_ONCE: &str = "bt_once";

/// The saved BMS, else the build's (`preset`); a forgotten one stays so.
pub(super) fn load(nvs: &EspNvs<NvsDefault>, preset: Option<Battery>) -> Option<Battery> {
    let stored = read(nvs, BATTERY, |s| Ok::<_, ()>(s.to_string()));
    Battery::from_stored(stored.as_deref(), preset)
}

impl Settings {
    pub fn battery(&self) -> Option<Battery> {
        self.battery
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `None` stops reading any BMS.
    pub fn save_battery(&self, battery: Option<Battery>) -> anyhow::Result<()> {
        // Forgotten is stored too: the build's BMS does not come back.
        let stored = battery
            .as_ref()
            .map_or_else(|| Battery::FORGOTTEN.to_string(), Battery::to_form);
        self.keep(BATTERY, Some(stored), &self.battery, battery)
    }

    /// Keep Bluetooth at the next start even with no BMS saved, to look for one.
    pub fn ask_bluetooth_once(&self) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_u8(BLUETOOTH_ONCE, 1)?;
        Ok(())
    }

    /// Whether this start was asked to keep Bluetooth; the request is used up.
    pub fn take_bluetooth_once(&self) -> anyhow::Result<bool> {
        let nvs = self.nvs.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = nvs.get_u8(BLUETOOTH_ONCE)?.is_some();
        if asked {
            nvs.remove(BLUETOOTH_ONCE)?;
        }
        Ok(asked)
    }
}
