//! Looking for Felicity batteries (power_core::felicity): their access
//! points among the networks the radio hears, and their port on the home
//! network's other addresses. For the Felicity driver and the BMS search.

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc::Sender;
use std::time::Duration;

use power_core::felicity::{self, Basic, Found};

use crate::network::Command;
use crate::status::Status;

/// A home network's device answers a connection within milliseconds; no
/// answer in this long, nothing listens there.
const PROBE: Duration = Duration::from_millis(300);
/// For the radio to scan when asked; scans are rationed to one in 8 s.
const SCAN: Duration = Duration::from_secs(4);
/// A battery answers within about a second.
pub(super) const ANSWER: Duration = Duration::from_secs(5);

/// This device's address on the home network, when linked.
pub(super) fn home_address(status: &Status) -> Option<Ipv4Addr> {
    match status.link() {
        power_core::api::Link::Connected { ip, .. } => ip.parse().ok(),
        _ => None,
    }
}

/// Every battery on the air and on the home network.
pub(super) fn everywhere(status: &Status, network: Option<&Sender<Command>>) -> Vec<Found> {
    let mut found = on_air(status, network);
    if let Some(own) = home_address(status) {
        for battery in on_home_network(own, |_| false) {
            felicity::add(&mut found, battery);
        }
    }
    found
}

/// Batteries whose access point the radio hears, after a fresh scan.
pub(super) fn on_air(status: &Status, network: Option<&Sender<Command>>) -> Vec<Found> {
    if let Some(network) = network {
        if network.send(Command::Scan).is_ok() {
            std::thread::sleep(SCAN);
        }
    }
    let networks = status.networks();
    felicity::on_air(networks.iter().map(|n| (n.ssid.as_str(), n.rssi)))
}

/// Batteries on the home network around `own`, one address at a time;
/// stops at the first one `enough` is satisfied with.
pub(super) fn on_home_network(own: Ipv4Addr, mut enough: impl FnMut(&Found) -> bool) -> Vec<Found> {
    let mut found = Vec::new();
    for address in felicity::neighbours(own) {
        let Some(basic) = probe(address) else {
            continue;
        };
        log::info!("felicity: {} at {address}", basic.wifi_serial);
        let battery = Found {
            serial: basic.wifi_serial,
            address: Some(address),
            rssi: None,
        };
        let stop = enough(&battery);
        felicity::add(&mut found, battery);
        if stop {
            break;
        }
    }
    found
}

/// What answers at `address` on the battery's port, if a battery does.
fn probe(address: Ipv4Addr) -> Option<Basic> {
    let to = SocketAddr::from((address, felicity::PORT));
    let mut stream = TcpStream::connect_timeout(&to, PROBE).ok()?;
    stream.set_read_timeout(Some(ANSWER)).ok()?;
    stream.set_write_timeout(Some(ANSWER)).ok()?;
    felicity::basic(&felicity::ask(&mut stream, felicity::BASIC).ok()?)
}
