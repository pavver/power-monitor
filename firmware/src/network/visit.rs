//! A short visit to another network: the station leaves the home network,
//! joins `ssid`, hands the job the network's gateway, and goes home again,
//! whatever happened. For a device that has its own access point and
//! nothing else yet, such as a Felicity battery that was never put on
//! the home network. The setup access point, if up, stays up throughout.

use std::net::Ipv4Addr;

use power_core::api::Link;
use power_core::settings::WifiCredentials;

use super::Radio;

/// What runs on the visited network, with its gateway (or why it could not
/// be joined). It must end on its own: every connection it makes needs a
/// timeout, the radio is away from home until it returns.
pub type Job = Box<dyn FnOnce(Result<Ipv4Addr, String>) + Send>;

pub struct Visit {
    pub network: WifiCredentials,
    pub job: Job,
}

impl Radio {
    pub(super) fn visit(&mut self, visit: Visit) {
        let ssid = visit.network.ssid().to_string();
        log::info!("visiting {ssid}");
        self.status
            .set_link(Link::Connecting { ssid: ssid.clone() });
        self.leave(&ssid);
        let gateway = self.join_visited(&visit.network);
        if let Err(error) = &gateway {
            log::warn!("visiting {ssid}: {error}");
        }
        (visit.job)(gateway);
        self.leave(&ssid);
        log::info!("back from {ssid}");
        self.status.set_link(Link::Idle);
        self.keep_connected();
    }

    /// Leaves the network the station is on, if any, before and after a visit.
    fn leave(&mut self, ssid: &str) {
        if let Err(error) = self.wifi.disconnect() {
            log::warn!("visiting {ssid}: leaving: {error}");
        }
    }

    fn join_visited(&mut self, network: &WifiCredentials) -> Result<Ipv4Addr, String> {
        self.aim_station(network).map_err(|e| e.to_string())?;
        self.join().map_err(|e| e.to_string())?;
        self.wifi.wait_netif_up().map_err(|e| e.to_string())?;
        let info = self.wifi.wifi().sta_netif().get_ip_info();
        Ok(info.map_err(|e| e.to_string())?.subnet.gateway)
    }
}
