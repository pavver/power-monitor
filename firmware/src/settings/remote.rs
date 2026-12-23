//! Remote support's settings: whether it is on and which server, and who
//! this device is to that server.

use esp_idf_svc::nvs::{EspNvs, NvsDefault};
use power_core::remote::{Identity, RemoteSettings};
use std::sync::PoisonError;

use super::built_in::{built_in_identity, built_in_remote};
use super::{read, Settings};

const REMOTE: &str = "remote";
const IDENTITY: &str = "remote_id";

/// The saved settings, else the ones built in.
pub(super) fn load(nvs: &EspNvs<NvsDefault>) -> RemoteSettings {
    read(nvs, REMOTE, RemoteSettings::from_form).unwrap_or_else(built_in_remote)
}

impl Settings {
    pub fn remote(&self) -> RemoteSettings {
        self.remote
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn save_remote(&self, remote: RemoteSettings) -> anyhow::Result<()> {
        self.keep(REMOTE, Some(remote.to_form()), &self.remote, remote)
    }

    /// Who this device is to the remote server: the one built in for it
    /// (see `power_core::build`), else an id from the board's MAC with a
    /// secret made once and kept (see `Identity::bound`).
    pub fn identity(&self) -> anyhow::Result<Identity> {
        if let Some(identity) = built_in_identity() {
            return Ok(identity);
        }
        let stored = read(
            &self.nvs.lock().unwrap_or_else(PoisonError::into_inner),
            IDENTITY,
            |s| Identity::from_form(s).ok_or(()),
        );
        let (identity, changed) = Identity::bound(crate::mac(), stored, &crate::random());
        if changed {
            self.write(IDENTITY, &identity.to_form())?;
        }
        Ok(identity)
    }
}
