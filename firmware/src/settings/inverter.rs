//! The inverter's energy kept across restarts: its days (power_core::days)
//! and, for an inverter that counts no energy, the meter's counters.

use power_core::days::Days;
use power_core::inverter::Counters;

use super::{read, Settings};
use crate::locks::held;

const DAYS: &str = "inv_days";
const METER: &str = "inv_meter";

impl Settings {
    pub fn inverter_days(&self) -> Days {
        let nvs = held(&self.nvs);
        read(&nvs, DAYS, |s| Days::from_form(s).ok_or(())).unwrap_or_default()
    }

    pub fn save_inverter_days(&self, days: &Days) -> anyhow::Result<()> {
        self.write(DAYS, &days.to_form())
    }

    pub fn inverter_meter(&self) -> Option<Counters> {
        let nvs = held(&self.nvs);
        read(&nvs, METER, |s| Counters::parse(s).ok_or(()))
    }

    pub fn save_inverter_meter(&self, counters: &Counters) -> anyhow::Result<()> {
        self.write(METER, &counters.to_text())
    }
}
