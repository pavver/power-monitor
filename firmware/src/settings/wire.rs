//! What an automatic build found on a serial line, by its name, so a
//! restart asks it at once instead of searching: the BMS line's protocol
//! (`bms-wired-auto`).

use super::{read, Settings};

#[cfg(feature = "bms-wired-auto")]
const BMS: &str = "wire_bms";

impl Settings {
    #[cfg(feature = "bms-wired-auto")]
    pub fn wired_bms(&self) -> Option<String> {
        self.wired(BMS)
    }

    #[cfg(feature = "bms-wired-auto")]
    pub fn save_wired_bms(&self, name: &str) -> anyhow::Result<()> {
        self.write(BMS, name)
    }

    fn wired(&self, key: &str) -> Option<String> {
        let nvs = self.nvs.lock().unwrap();
        read(&nvs, key, |s| Ok::<_, ()>(s.to_string()))
    }
}
