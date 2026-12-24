//! Remote support's settings: whether it is on and which server, and who
//! this device is to that server.

use esp_idf_svc::nvs::{EspNvs, NvsDefault};
use power_core::remote::{Identity, RemoteSettings};

use super::built_in::{built_in_identity, built_in_remote};
use super::{current, read, Settings};
use crate::locks::held;
#[cfg(feature = "remote")]
use crate::locks::writing;

const REMOTE: &str = "remote";
const IDENTITY: &str = "remote_id";

/// The saved settings, else the ones built in.
pub(super) fn load(nvs: &EspNvs<NvsDefault>) -> RemoteSettings {
    read(nvs, REMOTE, RemoteSettings::from_form).unwrap_or_else(built_in_remote)
}

impl Settings {
    pub fn remote(&self) -> RemoteSettings {
        current(&self.remote)
    }

    pub fn save_remote(&self, remote: RemoteSettings) -> anyhow::Result<()> {
        self.keep(REMOTE, Some(remote.to_form()), &self.remote, remote)
    }

    /// Holds `remote` without storing it: a change on trial (see
    /// `Remote::try_server`). A restart goes back to the settings stored.
    #[cfg(feature = "remote")]
    pub fn hold_remote(&self, remote: RemoteSettings) {
        *writing(&self.remote) = remote;
    }

    /// Who this device is to the remote server: the one built in for it
    /// (see `power_core::build`), else an id from the board's MAC with a
    /// secret made once and kept (see `Identity::bound`).
    pub fn identity(&self) -> anyhow::Result<Identity> {
        if let Some(identity) = built_in_identity() {
            return Ok(identity);
        }
        // One lock from reading to writing: two threads asking at once on
        // the first start would each make a secret, and keep different ones.
        let nvs = held(&self.nvs);
        let stored = read(&nvs, IDENTITY, |s| Identity::from_form(s).ok_or(()));
        let (identity, changed) = Identity::bound(crate::mac(), stored, &crate::random());
        if changed {
            nvs.set_str(IDENTITY, &identity.to_form())?;
        }
        Ok(identity)
    }
}
