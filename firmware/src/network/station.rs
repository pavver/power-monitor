//! The station's side of Wi-Fi: pointing it at a network, joining it,
//! and the configuration it is given.

use esp_idf_svc::sys::{
    esp, esp_wifi_get_config, esp_wifi_set_config, wifi_auth_mode_t_WIFI_AUTH_OPEN,
    wifi_auth_mode_t_WIFI_AUTH_WPA2_PSK, wifi_config_t, wifi_interface_t_WIFI_IF_STA, EspError,
};
use esp_idf_svc::wifi::{AuthMethod, ClientConfiguration};
use power_core::api::Link;
use power_core::message::Notice;
use power_core::radio;
use power_core::settings::WifiCredentials;

use super::{Radio, JOIN_ATTEMPTS, JOIN_WAIT};

impl Radio {
    /// Points the station at `credentials`, on the channel and access point
    /// heard in the last scan when there is one. Leaves the access point alone.
    pub(super) fn aim_station(&self, credentials: &WifiCredentials) -> anyhow::Result<()> {
        let target = radio::strongest(&self.seen, credentials.ssid());
        let mut conf = wifi_config_t::default();
        // SAFETY: the driver is initialised; the station view of the union is
        // the one read and written for WIFI_IF_STA.
        unsafe {
            esp!(esp_wifi_get_config(wifi_interface_t_WIFI_IF_STA, &mut conf))?;
            let sta = &mut conf.sta;
            sta.ssid =
                padded(credentials.ssid()).ok_or_else(|| anyhow::anyhow!("ssid too long"))?;
            sta.password = padded(credentials.password())
                .ok_or_else(|| anyhow::anyhow!("password too long"))?;
            sta.threshold.authmode = if credentials.password().is_empty() {
                wifi_auth_mode_t_WIFI_AUTH_OPEN
            } else {
                wifi_auth_mode_t_WIFI_AUTH_WPA2_PSK
            };
            sta.channel = target.map_or(0, |t| t.channel);
            sta.bssid_set = target.is_some();
            sta.bssid = target.map_or([0; 6], |t| t.bssid);
            esp!(esp_wifi_set_config(wifi_interface_t_WIFI_IF_STA, &mut conf))?;
        }
        Ok(())
    }

    pub(super) fn connect(&mut self, credentials: &WifiCredentials) -> anyhow::Result<()> {
        let ssid = credentials.ssid().to_string();
        self.status
            .set_link(Link::Connecting { ssid: ssid.clone() });
        let result = self.join().and_then(|()| self.wifi.wait_netif_up());
        if let Err(error) = result {
            log::warn!("wifi connect {ssid}: {error}");
            let reason = if radio::strongest(&self.seen, &ssid).is_some() || self.seen.is_empty() {
                "не вдалося підключитися — неправильний пароль або мережа відхилила підключення"
            } else {
                "мережу не знайдено поруч"
            };
            self.fail(credentials, reason);
            anyhow::bail!(error);
        }
        let ip = self.wifi.wifi().sta_netif().get_ip_info()?.ip.to_string();
        log::info!("wifi connected to {ssid}, ip {ip}");
        self.report_if_new(&ip);
        self.status.set_link(Link::Connected { ssid, ip });
        crate::clock::start_sntp();
        Ok(())
    }

    /// Associates with the network the station is aimed at, retrying a
    /// dropped attempt.
    pub(super) fn join(&mut self) -> Result<(), EspError> {
        let mut result = Ok(());
        for attempt in 1..=JOIN_ATTEMPTS {
            self.wifi.wifi_mut().connect()?;
            result = self
                .wifi
                .wifi_wait_while(|| self.wifi.is_connected().map(|c| !c), Some(JOIN_WAIT));
            if result.is_ok() {
                return result;
            }
            log::warn!("wifi join attempt {attempt} of {JOIN_ATTEMPTS} failed");
            // Ends the attempt still in progress, so the next starts clean.
            if let Err(error) = self.wifi.wifi_mut().disconnect() {
                log::warn!("wifi: ending the attempt: {error}");
            }
        }
        result
    }

    /// Remembers the address and tells the chat when it differs from the last one.
    pub(super) fn report_if_new(&self, ip: &str) {
        if self.settings.last_ip().as_deref() == Some(ip) {
            return;
        }
        if let Err(error) = self.settings.save_last_ip(ip) {
            log::error!("saving address: {error}");
        }
        if let Err(error) = self.notices.send(Notice::Address(ip.to_string())) {
            log::warn!("wifi: telling the notifier the address: {error}");
        }
    }

    pub(super) fn fail(&self, credentials: &WifiCredentials, reason: &str) {
        self.status.set_link(Link::Failed {
            ssid: credentials.ssid().to_string(),
            reason: reason.to_string(),
        });
    }
}

/// The station's configuration: the saved network, or none. Without saved
/// credentials the station only scans; an open threshold keeps the driver
/// from warning about the empty password.
pub(super) fn station(saved: Option<&WifiCredentials>) -> anyhow::Result<ClientConfiguration> {
    let idle = || ClientConfiguration {
        auth_method: AuthMethod::None,
        ..Default::default()
    };
    Ok(saved.map(client).transpose()?.unwrap_or_else(idle))
}

pub(super) fn client(credentials: &WifiCredentials) -> anyhow::Result<ClientConfiguration> {
    let auth_method = if credentials.password().is_empty() {
        AuthMethod::None
    } else {
        AuthMethod::WPA2Personal
    };
    Ok(ClientConfiguration {
        ssid: credentials
            .ssid()
            .try_into()
            .map_err(|_| anyhow::anyhow!("ssid too long"))?,
        password: credentials
            .password()
            .try_into()
            .map_err(|_| anyhow::anyhow!("password too long"))?,
        auth_method,
        ..Default::default()
    })
}

/// `text` in a zero-padded driver field, or `None` when it does not fit.
pub(super) fn padded<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut field = [0u8; N];
    field
        .get_mut(..text.len())?
        .copy_from_slice(text.as_bytes());
    Some(field)
}
