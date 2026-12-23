//! The Felicity battery chosen on the page, and where it was last found.

use esp_idf_svc::nvs::{EspNvs, NvsDefault};
use power_core::felicity::Saved;
use std::sync::PoisonError;

use super::{read, Settings};

const FELICITY: &str = "felicity";

pub(super) fn load(nvs: &EspNvs<NvsDefault>) -> Option<Saved> {
    read(nvs, FELICITY, |s| Saved::from_form(s).ok_or(()))
}

impl Settings {
    pub fn felicity(&self) -> Option<Saved> {
        self.felicity
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `None` stops reading it.
    pub fn save_felicity(&self, saved: Option<Saved>) -> anyhow::Result<()> {
        let stored = saved.as_ref().map(Saved::to_form);
        self.keep(FELICITY, stored, &self.felicity, saved)
    }
}
