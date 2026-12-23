//! What an automatic build found on a serial line, by its name, so a
//! restart asks it at once instead of searching: the BMS line's protocol
//! (`bms-wired-auto`) and the inverter's model (`inverter-auto`).

use super::{read, Settings};
use std::sync::PoisonError;

#[cfg(feature = "bms-wired-auto")]
const BMS: &str = "wire_bms";
#[cfg(feature = "inverter-auto")]
const INVERTER: &str = "wire_inv";

impl Settings {
    #[cfg(feature = "bms-wired-auto")]
    pub fn wired_bms(&self) -> Option<String> {
        self.wired(BMS)
    }

    #[cfg(feature = "bms-wired-auto")]
    pub fn save_wired_bms(&self, name: &str) -> anyhow::Result<()> {
        self.write(BMS, name)
    }

    #[cfg(feature = "inverter-auto")]
    pub fn wired_inverter(&self) -> Option<String> {
        self.wired(INVERTER)
    }

    #[cfg(feature = "inverter-auto")]
    pub fn save_wired_inverter(&self, name: &str) -> anyhow::Result<()> {
        self.write(INVERTER, name)
    }

    fn wired(&self, key: &str) -> Option<String> {
        let nvs = self.nvs.lock().unwrap_or_else(PoisonError::into_inner);
        read(&nvs, key, |s| Ok::<_, ()>(s.to_string()))
    }
}
