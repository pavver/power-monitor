//! Wi-Fi. One thread owns the driver; the web server sends it commands.
//!
//! While the station has no link to the home network, or a phone is still on
//! it, the setup access point runs alongside the station, with a DNS
//! responder for the captive portal. It closes once the station is linked and
//! nobody is on it (or when the page asks), and opens again when the link is
//! lost and a reconnect fails.
//!
//! Once the setup access point runs, only the station's configuration is
//! touched: re-applying the access point's restarts it and drops every phone,
//! closing the portal before it can show a failed connection.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::netif::{EspNetif, NetifStack};
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys::{
    esp, esp_wifi_ap_get_sta_list, esp_wifi_set_mode, wifi_mode_t_WIFI_MODE_STA, wifi_sta_list_t,
};
use esp_idf_svc::wifi::{AuthMethod, BlockingWifi, Configuration, EspWifi, WifiDriver};
use power_core::api::SetupAp;
use power_core::message::Notice;
use power_core::portal::{portal_url, SETUP_IP};
use power_core::radio::{self, Seen, SetupApStep};
use power_core::reset;
use power_core::settings::WifiCredentials;

use crate::settings::Settings;
use crate::status::Status;

mod setup_ap;
mod station;

use station::station;
#[cfg(feature = "bms-felicity")]
mod visit;
pub use setup_ap::setup_login;
use setup_ap::{announce_channel_switches, offer_portal_uri, setup_ap, setup_ap_netif, spawn_dns};
#[cfg(feature = "bms-felicity")]
pub use visit::Visit;

const RECONNECT_EVERY: Duration = Duration::from_secs(10);
/// Scans disturb clients of the setup access point, so they are rationed.
const SCAN_AT_MOST_EVERY: Duration = Duration::from_secs(8);
/// The driver makes one association attempt per connect and does not retry;
/// the first often fails while the access point moves to the router's
/// channel. Attempts × wait plus the address wait stay within the page's 60 s.
const JOIN_ATTEMPTS: u32 = 3;
const JOIN_WAIT: Duration = Duration::from_secs(10);
/// After a join from the page the setup network waits this long for the
/// phone, which the channel change may have dropped, to come back.
const HOLD_AFTER_JOIN: Duration = Duration::from_secs(180);

pub enum Command {
    Scan,
    Connect(WifiCredentials),
    /// Like `Connect`, chosen over remote support: kept only once the
    /// server is reached through it.
    #[cfg(feature = "remote")]
    TryNetwork(WifiCredentials),
    /// The user is moving to the home network, or setup is complete.
    CloseSetup,
    /// A short visit to another network, back home after it.
    #[cfg(feature = "bms-felicity")]
    Visit(Visit),
}

type Wifi = BlockingWifi<EspWifi<'static>>;

/// A network chosen over remote support, on trial since `started_ms`.
#[cfg(feature = "remote")]
struct Trial {
    network: WifiCredentials,
    started_ms: u64,
}

struct Radio {
    wifi: Wifi,
    setup_ap: bool,
    /// The captive portal's DNS responder; it outlives the access point.
    dns_running: bool,
    /// Until when the setup network stays up for a phone to come back.
    hold_until: Option<Instant>,
    last_scan: Option<Instant>,
    /// Access points heard in the last scan.
    seen: Vec<Seen>,
    /// The last join of the saved network, aimed by that scan, failed.
    join_failed: bool,
    /// The last try of the saved network when no scan heard it.
    blind_join: Option<Instant>,
    /// Until when the saved network is left alone: the owner asked for the
    /// setup network (`ask_for_setup`) and has not chosen a network since.
    setup_asked_until: Option<Instant>,
    /// A network chosen over remote support, joined but not yet saved.
    #[cfg(feature = "remote")]
    trial: Option<Trial>,
    settings: Arc<Settings>,
    status: Arc<Status>,
    notices: Sender<Notice>,
}

/// Set before `start` when the owner asked for the setup network by quick
/// power-ons (power_core::reset): it opens without joining the saved one.
static SETUP_ASKED: AtomicBool = AtomicBool::new(false);

/// The next `start` opens the setup network for `reset::SETUP_ASKED_FOR`.
pub fn ask_for_setup() {
    SETUP_ASKED.store(true, Ordering::Relaxed);
}

pub fn start(
    modem: Modem<'static>,
    sys_loop: EspSystemEventLoop,
    nvs: EspDefaultNvsPartition,
    settings: Arc<Settings>,
    status: Arc<Status>,
    notices: Sender<Notice>,
) -> anyhow::Result<Sender<Command>> {
    let driver = WifiDriver::new(modem, sys_loop.clone(), Some(nvs))?;
    let esp_wifi = EspWifi::wrap_all(driver, EspNetif::new(NetifStack::Sta)?, setup_ap_netif()?)?;
    let wifi = BlockingWifi::wrap(esp_wifi, sys_loop)?;
    let mut network = Radio {
        wifi,
        setup_ap: false,
        dns_running: false,
        hold_until: None,
        last_scan: None,
        seen: Vec::new(),
        join_failed: false,
        blind_join: None,
        setup_asked_until: SETUP_ASKED
            .load(Ordering::Relaxed)
            .then(|| Instant::now() + reset::SETUP_ASKED_FOR),
        #[cfg(feature = "remote")]
        trial: None,
        settings,
        status,
        notices,
    };
    network.boot()?;
    let (commands, inbox) = command_channel();
    // A visit (bms-felicity) runs its job here: a connection and a JSON answer.
    let stack = if cfg!(feature = "bms-felicity") {
        7 * 1024
    } else {
        5 * 1024
    };
    crate::tasks::spawn("network", stack, move || network.run(inbox))?;
    Ok(commands)
}

/// The command channel, made outside `start`. A channel has 64-byte aligned
/// parts; with one among its locals `start` realigns its stack, and the
/// compiler then misreads the arguments passed on the stack: the device
/// crashed on its first Wi-Fi join with a broken `notices`. The build checks
/// for this (check-stack-args.py).
#[inline(never)]
fn command_channel() -> (Sender<Command>, Receiver<Command>) {
    mpsc::channel()
}

impl Radio {
    fn boot(&mut self) -> anyhow::Result<()> {
        let saved = self.settings.wifi();
        self.wifi
            .set_configuration(&Configuration::Client(station(saved.as_ref())?))?;
        self.wifi.start()?;
        if let Some(saved) = saved.as_ref().filter(|_| !self.setup_asked()) {
            if self.connect(saved).is_ok() {
                return Ok(());
            }
        }
        // The access point comes first, on the saved network's channel, so
        // joining that network afterwards does not move it. Should it fail,
        // the station goes on and the next check tries it again.
        if let Err(error) = self.start_setup_ap() {
            log::error!("opening the setup access point: {error:#}");
        }
        Ok(())
    }

    /// Commands as they come; the link is checked on a fixed beat, however
    /// often the page asks for scans.
    fn run(mut self, inbox: Receiver<Command>) {
        let mut next_check = Instant::now() + RECONNECT_EVERY;
        loop {
            crate::watchdog::beat(crate::watchdog::Duty::Network);
            match inbox.recv_timeout(next_check.saturating_duration_since(Instant::now())) {
                Ok(Command::Scan) => self.scan(),
                Ok(Command::Connect(credentials)) => self.switch_to(credentials),
                #[cfg(feature = "remote")]
                Ok(Command::TryNetwork(credentials)) => self.try_network(credentials),
                Ok(Command::CloseSetup) => self.close_setup(),
                #[cfg(feature = "bms-felicity")]
                Ok(Command::Visit(visit)) => {
                    self.visit(visit);
                    next_check = Instant::now() + RECONNECT_EVERY;
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.check_link();
                    next_check = Instant::now() + RECONNECT_EVERY;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Reconnects if needed, then opens or closes the setup access point.
    fn check_link(&mut self) {
        #[cfg(feature = "remote")]
        self.settle_trial();
        self.keep_connected();
        let linked = self.wifi.is_connected().unwrap_or(false);
        let held = self.hold_until.is_some_and(|until| Instant::now() < until);
        match radio::setup_ap_step(self.setup_ap, linked, self.phones(), held) {
            SetupApStep::Open => {
                log::warn!("no link to the home network: opening the setup access point");
                if let Err(error) = self.start_setup_ap() {
                    log::error!("opening the setup access point: {error}");
                }
            }
            SetupApStep::Close => {
                log::info!("linked and nobody on the setup access point");
                self.close_setup_ap();
            }
            SetupApStep::Keep => self.keep_dns(),
        }
    }

    /// Phones on the setup access point.
    fn phones(&self) -> usize {
        if !self.setup_ap {
            return 0;
        }
        let mut list = wifi_sta_list_t::default();
        // SAFETY: the driver runs with the access point up; the list is ours.
        match esp!(unsafe { esp_wifi_ap_get_sta_list(&mut list) }) {
            Ok(()) => list.num.max(0) as usize,
            Err(error) => {
                log::warn!("listing setup access point clients: {error}");
                // Unknown counts as someone there: never cut a phone off.
                1
            }
        }
    }

    fn scan(&mut self) {
        if self
            .last_scan
            .is_some_and(|at| at.elapsed() < SCAN_AT_MOST_EVERY)
        {
            return;
        }
        self.last_scan = Some(Instant::now());
        match self.wifi.scan() {
            Ok(found) => {
                self.seen = found
                    .into_iter()
                    .map(|ap| Seen {
                        ssid: ap.ssid.to_string(),
                        rssi: ap.signal_strength,
                        channel: ap.channel,
                        bssid: ap.bssid,
                        secure: !matches!(ap.auth_method, None | Some(AuthMethod::None)),
                    })
                    .collect();
                self.status.set_networks(radio::networks(&self.seen));
            }
            Err(error) => log::warn!("wifi scan: {error}"),
        }
    }

    /// Whether the owner's ask for the setup network still holds.
    fn setup_asked(&self) -> bool {
        self.setup_asked_until
            .is_some_and(|until| Instant::now() < until)
    }

    /// Joins a network chosen on the page; it is saved only once it works.
    fn switch_to(&mut self, credentials: WifiCredentials) {
        if self.join_chosen(&credentials) {
            if let Err(error) = self.settings.save_wifi(credentials) {
                log::error!("saving wifi: {error}");
            }
        }
    }

    /// Leaves the network for `credentials`'s; whether it joined.
    fn join_chosen(&mut self, credentials: &WifiCredentials) -> bool {
        self.setup_asked_until = None;
        #[cfg(feature = "remote")]
        {
            self.trial = None;
        }
        if let Err(error) = self.wifi.disconnect() {
            log::warn!("wifi: leaving the network: {error}");
        }
        if let Err(error) = self.aim_station(credentials) {
            self.fail(credentials, &error.to_string());
            return false;
        }
        let joined = self.connect(credentials).is_ok();
        if joined {
            self.hold_until = Some(Instant::now() + HOLD_AFTER_JOIN);
        }
        joined
    }

    /// Joins a network chosen over remote support: kept only once the
    /// server is reached through it (power_core::wifi_trial).
    #[cfg(feature = "remote")]
    fn try_network(&mut self, credentials: WifiCredentials) {
        if self.join_chosen(&credentials) {
            log::info!(
                "wifi: {} on trial until the server answers",
                credentials.ssid()
            );
            self.trial = Some(Trial {
                network: credentials,
                started_ms: crate::status::now_ms(),
            });
        }
    }

    /// Settles a network on trial: saved once the server answered through
    /// it, else left for the saved one.
    #[cfg(feature = "remote")]
    fn settle_trial(&mut self) {
        use power_core::remote::wifi_trial::{trial_step, TrialStep};
        let Some(trial) = &self.trial else { return };
        let now = crate::status::now_ms();
        match trial_step(trial.started_ms, now, self.status.server_contact_ms()) {
            TrialStep::Wait => {}
            TrialStep::Keep => {
                if let Some(trial) = self.trial.take() {
                    log::info!(
                        "wifi: the server answered through {}: kept",
                        trial.network.ssid()
                    );
                    if let Err(error) = self.settings.save_wifi(trial.network) {
                        log::error!("saving wifi: {error}");
                    }
                }
            }
            TrialStep::GoBack => {
                log::warn!(
                    "wifi: no server through {}: back to the saved network",
                    trial.network.ssid()
                );
                self.trial = None;
                if let Err(error) = self.wifi.disconnect() {
                    log::warn!("wifi: leaving the network: {error}");
                }
            }
        }
    }

    /// The page asks: the user moves to the home network. Refused while the
    /// station is not connected: the setup network would be the only way back in.
    fn close_setup(&mut self) {
        if !self.setup_ap {
            return;
        }
        if !self.wifi.is_connected().unwrap_or(false) {
            log::warn!("not closing the setup access point: wifi is not connected");
            return;
        }
        // Lets the page's reply reach the phone before its network goes away.
        thread::sleep(Duration::from_secs(1));
        self.close_setup_ap();
    }

    /// Leaves only the station, which keeps its link.
    fn close_setup_ap(&mut self) {
        self.hold_until = None;
        // SAFETY: a mode change on the started driver; the station keeps its link.
        if let Err(error) = esp!(unsafe { esp_wifi_set_mode(wifi_mode_t_WIFI_MODE_STA) }) {
            log::warn!("closing the setup access point: {error}");
            return;
        }
        self.setup_ap = false;
        self.status.set_setup_ap(None);
        log::info!("setup access point closed");
    }

    /// Reconnects to the saved network after a drop. While phones may be on
    /// the setup network, only when the saved network was heard, so the radio
    /// does not sweep every channel each time; now and then it listens again.
    fn keep_connected(&mut self) {
        if self.setup_asked() {
            return;
        }
        let Some(saved) = self.settings.wifi() else {
            return;
        };
        if self.wifi.is_connected().unwrap_or(false) {
            return;
        }
        // A network on trial that dropped is given up: back to the saved one.
        #[cfg(feature = "remote")]
        {
            self.trial = None;
        }
        let heard = self.heard(saved.ssid());
        if self.setup_ap && !heard {
            if !radio::blind_join_due(self.blind_join.map(|at| at.elapsed())) {
                return;
            }
            self.blind_join = Some(Instant::now());
        }
        if self.aim_station(&saved).is_ok() {
            let joined = self.connect(&saved);
            self.join_failed = joined.is_err();
            if let Err(error) = joined {
                log::warn!("wifi: joining the saved network: {error}");
            }
        }
    }

    /// Whether `ssid` is on the air, scanning again when the last scan
    /// missed it or aimed a join that failed, and is old (radio::rescan_due).
    fn heard(&mut self, ssid: &str) -> bool {
        let heard = radio::strongest(&self.seen, ssid).is_some();
        if radio::rescan_due(
            heard,
            self.join_failed,
            self.last_scan.map(|at| at.elapsed()),
        ) {
            self.scan();
        }
        radio::strongest(&self.seen, ssid).is_some()
    }

    /// Starts the setup network on the channel the station is most likely to
    /// join, so that joining it later does not move the phones' channel.
    /// Expects the station to be started (it scans first).
    fn start_setup_ap(&mut self) -> anyhow::Result<()> {
        self.scan();
        let preferred = self.settings.wifi();
        let channel = radio::setup_channel(&self.seen, preferred.as_ref().map(|w| w.ssid()));
        self.wifi.stop()?;
        if let Err(error) = self.start_mixed(preferred.as_ref(), channel) {
            // A stopped radio would stay off: the station again.
            self.restart_station(preferred.as_ref());
            return Err(error);
        }
        self.setup_ap = true;
        // Not fatal: without it phones still reach the page through DNS.
        if let Err(error) = offer_portal_uri(self.wifi.wifi().ap_netif()) {
            log::warn!("setup access point: portal address not offered: {error:#}");
        }
        log::info!(
            "setup access point {} on channel {channel} at {}",
            setup_login().ssid,
            portal_url()
        );
        self.status
            .set_setup_ap(Some(SetupAp::new(setup_login().ssid)));
        self.keep_dns();
        Ok(())
    }

    /// The portal's DNS for as long as the setup network is open; one that
    /// would not start is tried again on the next look.
    fn keep_dns(&mut self) {
        if !self.setup_ap || self.dns_running {
            return;
        }
        match spawn_dns(SETUP_IP) {
            Ok(()) => self.dns_running = true,
            Err(error) => log::error!("setup access point: dns: {error:#}"),
        }
    }

    /// The stopped driver started again with the station and the setup
    /// access point on `channel`.
    fn start_mixed(
        &mut self,
        preferred: Option<&WifiCredentials>,
        channel: u8,
    ) -> anyhow::Result<()> {
        self.wifi.set_configuration(&Configuration::Mixed(
            station(preferred)?,
            setup_ap(channel)?,
        ))?;
        announce_channel_switches()?;
        self.wifi.start()?;
        Ok(())
    }

    /// The stopped driver started again with the station alone.
    fn restart_station(&mut self, preferred: Option<&WifiCredentials>) {
        let started = station(preferred)
            .and_then(|sta| Ok(self.wifi.set_configuration(&Configuration::Client(sta))?))
            .and_then(|()| Ok(self.wifi.start()?));
        if let Err(error) = started {
            log::error!("wifi: starting the station again: {error:#}");
        }
    }
}
