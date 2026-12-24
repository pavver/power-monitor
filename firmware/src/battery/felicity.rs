//! A Felicity battery over Wi-Fi (power_core::felicity): no Bluetooth. One
//! thread does everything with the battery, one thing at a time: a search
//! (its access point on the air, or the battery on the home network), a
//! join (a short visit to its access point to give it the home network),
//! and, while one is chosen, a reading every `POLL`.
//!
//! The battery is known by its module's serial; where it is on the home
//! network is kept too, and looked for again when it stops answering
//! there (the router may have given it another address).

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use power_core::battery::Reading;
use power_core::felicity::{self, Found, Saved, AP_PASSWORD};
use power_core::settings::WifiCredentials;
use power_core::startup::Step;
use serde::Serialize;

use super::Source;
use crate::network::{Command, Visit};
use crate::settings::Settings;
use crate::status::Status;
use crate::watched::Watched;

use super::felicity_search::{self as search, home_address, ANSWER};

/// The battery's values change slowly; its module is small.
const POLL: Duration = Duration::from_secs(10);
/// Reaching a battery where it was last found, and each answer.
const CONNECT: Duration = Duration::from_secs(3);
/// For the answer to a request to get out before the radio leaves home.
const ANSWERED: Duration = Duration::from_secs(5);
/// Readings that fail in a row before it is looked for elsewhere.
const LOST_AFTER: u32 = 3;
/// Between searches for a battery that is gone: each takes over a minute
/// of connections across the home network.
const SEARCH_AGAIN: Duration = Duration::from_secs(60);
/// The visit to the battery's access point: joining it (up to about 45 s)
/// and the exchange; the radio is back home after this anyway.
const VISIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
enum Link {
    #[default]
    Off,
    /// Looking for the chosen battery on the home network.
    Seeking,
    Connected,
    Failed,
}

#[derive(Default)]
struct State {
    search_asked: bool,
    searching: bool,
    found: Vec<Found>,
    /// The serial to give the home network to.
    join_asked: Option<String>,
    joining: Option<String>,
    /// How the last join went.
    joined: Option<Result<String, String>>,
    link: Link,
    error: Option<String>,
    device: Option<felicity::Basic>,
    reading: Option<(Instant, Reading)>,
    failures: u32,
}

#[derive(Clone)]
pub struct Bms {
    shared: Arc<Watched<State>>,
    settings: Arc<Settings>,
    status: Arc<Status>,
    network: Arc<OnceLock<Sender<Command>>>,
}

impl Source for Bms {
    #[cfg(notifier)]
    fn recent_reading(&self, max_age: Duration) -> Option<Reading> {
        self.settings.felicity()?;
        let state = self.lock();
        crate::watched::fresh(&state.reading, max_age)
    }

    /// Nothing to let go of: no Bluetooth, and a connection lasts one exchange.
    fn stand_down(&self, _: Duration) {}
}

enum Job {
    Search,
    Join(String),
    Read(Saved),
}

impl Bms {
    pub fn start(settings: Arc<Settings>, status: Arc<Status>) -> anyhow::Result<Self> {
        let network = Arc::new(OnceLock::new());
        Watched::spawn(
            "felicity",
            |shared| Self {
                shared,
                settings,
                status,
                network,
            },
            Self::run,
        )
    }

    /// The network thread, which a join visits the battery's access point through.
    pub fn attach(&self, network: Sender<Command>) {
        if self.network.set(network).is_err() {
            log::warn!("felicity: the network thread was attached already");
        }
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let saved = self.settings.felicity();
        let state = self.lock();
        let reading = super::reading_view(&state.reading);
        let device = state.device.as_ref().map(|d| {
            serde_json::json!({ "model": format!("Felicity {}/{}", d.kind, d.sub_kind), "hardware": d.serial, "software": d.version })
        });
        let joined = state.joined.as_ref().map(|r| match r {
            Ok(serial) => serde_json::json!({ "serial": serial, "ok": true }),
            Err(error) => serde_json::json!({ "ok": false, "error": error }),
        });
        serde_json::json!({
            "felicity": true,
            "battery": saved.map(|s| serde_json::json!({ "name": s.serial, "address": s.address.map(|a| a.to_string()) })),
            "link": state.link,
            "error": state.error,
            "device": device,
            "reading": reading,
            "scanning": state.searching || state.search_asked,
            "found": state.found,
            "joining": state.joining.as_ref().or(state.join_asked.as_ref()),
            "joined": joined,
        })
    }

    /// Looks for batteries; the result shows up in `view`.
    pub fn scan(&self) -> Result<&'static str, String> {
        self.shared.ask_search(|state| state.search_asked = true)
    }

    /// Reads `saved` from now on; where it is gets looked for if unknown.
    pub fn choose(&self, saved: Option<Saved>) -> Result<(), String> {
        // Under the lock: a reading of the battery chosen before, taken
        // meanwhile, is kept or dropped as a whole (see `is_chosen`).
        let mut state = self.lock();
        self.settings
            .save_felicity(saved)
            .map_err(|e| e.to_string())?;
        state.device = None;
        state.reading = None;
        state.error = None;
        state.failures = 0;
        drop(state);
        self.shared.changed.notify_all();
        Ok(())
    }

    /// Gives the battery whose access point is `serial` the home network,
    /// then reads it once it shows up there.
    pub fn join(&self, serial: &str) -> Result<(), String> {
        let serial = felicity::serial_of_ssid(serial).ok_or("це не батарея Felicity")?;
        if self.settings.wifi().is_none() {
            return Err("пристрій ще не в домашній мережі".into());
        }
        let serial = serial.to_string();
        self.update(|state| {
            state.join_asked = Some(serial);
            state.joined = None;
        });
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared.lock()
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        self.shared.update(change);
    }

    fn run(self) {
        loop {
            match self.next_job() {
                Job::Search => {
                    let found = self.search();
                    self.update(|state| {
                        state.searching = false;
                        state.found = found;
                    });
                }
                Job::Join(serial) => {
                    let result = self.give_home_network(&serial);
                    if result.is_ok() {
                        let saved = Saved {
                            serial: serial.clone(),
                            address: None,
                        };
                        if let Err(error) = self.choose(Some(saved)) {
                            log::error!("felicity: saving {serial}: {error}");
                        }
                    }
                    self.update(|state| {
                        state.joining = None;
                        state.joined = Some(result.map(|()| serial));
                    });
                }
                Job::Read(saved) => self.read(saved),
            }
        }
    }

    /// Sleeps until there is something to do: a reading is due every `POLL`.
    fn next_job(&self) -> Job {
        let mut state = self.lock();
        loop {
            if let Some(serial) = state.join_asked.take() {
                state.joining = Some(serial.clone());
                return Job::Join(serial);
            }
            if state.search_asked {
                state.search_asked = false;
                state.searching = true;
                return Job::Search;
            }
            let due = state
                .reading
                .as_ref()
                .map_or(Duration::ZERO, |(at, _)| POLL.saturating_sub(at.elapsed()));
            match self.settings.felicity() {
                Some(saved) if due.is_zero() || state.link != Link::Connected => {
                    if !self.home_linked() {
                        drop(state);
                        std::thread::sleep(POLL);
                        state = self.lock();
                        continue;
                    }
                    return Job::Read(saved);
                }
                Some(_) => {
                    state = self
                        .shared
                        .changed
                        .wait_timeout(state, due)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                None => {
                    state.link = Link::Off;
                    state = self
                        .shared
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// Whether `saved` is still the battery chosen: one forgotten or
    /// changed meanwhile has its say no more. Asked under the lock, which
    /// `choose` holds while it saves.
    fn is_chosen(&self, saved: &Saved) -> bool {
        self.settings
            .felicity()
            .is_some_and(|chosen| chosen.serial == saved.serial)
    }

    fn home_linked(&self) -> bool {
        home_address(&self.status).is_some()
    }

    /// One reading of `saved`, where it was last found or, after
    /// `LOST_AFTER` failures, wherever a search finds it now.
    fn read(&self, saved: Saved) {
        let lost = self.lock().failures >= LOST_AFTER;
        let address = match saved.address.filter(|_| !lost) {
            Some(address) => Some(address),
            None => self.relocate(&saved),
        };
        let result = match address {
            Some(address) => read_at(address).map(|(basic, reading)| (address, basic, reading)),
            None => Err("батарею не знайдено в домашній мережі".to_string()),
        };
        match result {
            Ok((address, basic, reading)) => {
                if basic
                    .as_ref()
                    .is_some_and(|b| b.wifi_serial != saved.serial)
                {
                    self.failed(&saved, "за цією адресою інша батарея".into());
                    return;
                }
                let mut state = self.lock();
                if !self.is_chosen(&saved) {
                    return;
                }
                state.link = Link::Connected;
                state.error = None;
                state.failures = 0;
                state.reading = Some((Instant::now(), reading));
                if basic.is_some() {
                    state.device = basic;
                }
                if saved.address != Some(address) {
                    let moved = Saved {
                        address: Some(address),
                        ..saved
                    };
                    if let Err(error) = self.settings.save_felicity(Some(moved)) {
                        log::error!("felicity: saving the address: {error}");
                    }
                }
                drop(state);
                self.shared.changed.notify_all();
                self.status.startup().done(Step::Bms);
            }
            Err(error) => self.failed(&saved, error),
        }
    }

    fn failed(&self, saved: &Saved, error: String) {
        log::warn!("felicity {}: {error}", saved.serial);
        let mut state = self.lock();
        if !self.is_chosen(saved) {
            return;
        }
        state.link = Link::Failed;
        state.error = Some(error);
        state.failures += 1;
        let failures = state.failures;
        drop(state);
        self.shared.changed.notify_all();
        self.status.startup().done(Step::Bms);
        // Not straight back at it; what the page asks for does not wait.
        let pause = if failures > LOST_AFTER {
            SEARCH_AGAIN
        } else {
            POLL
        };
        let state = self.lock();
        drop(
            self.shared
                .changed
                .wait_timeout_while(state, pause, |s| {
                    // A battery chosen anew starts with no failures.
                    s.join_asked.is_none() && !s.search_asked && s.failures != 0
                })
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Looks for `saved` on the home network.
    fn relocate(&self, saved: &Saved) -> Option<Ipv4Addr> {
        self.update(|state| state.link = Link::Seeking);
        let own = home_address(&self.status)?;
        search::on_home_network(own, |found| found.serial == saved.serial)
            .into_iter()
            .find(|f| f.serial == saved.serial)
            .and_then(|f| f.address)
    }

    fn search(&self) -> Vec<Found> {
        search::everywhere(&self.status, self.network.get())
    }

    /// Visits the battery's access point and gives it the home network.
    fn give_home_network(&self, serial: &str) -> Result<(), String> {
        let home = self
            .settings
            .wifi()
            .ok_or("пристрій ще не в домашній мережі")?;
        let network = self.network.get().ok_or("мережа ще не готова")?;
        let visited = WifiCredentials::parse(serial, AP_PASSWORD).map_err(|e| e.to_string())?;
        let offset = crate::clock::utc_offset_min();
        let (done, result) = mpsc::channel();
        let serial = serial.to_string();
        // The page's request for this is answered first: through remote
        // support that answer still has to reach the server.
        std::thread::sleep(ANSWERED);
        let job = Box::new(move |gateway: Result<Ipv4Addr, String>| {
            let gateway = gateway.map_err(|e| {
                format!("не вдалося під'єднатися до точки доступу батареї ({e}): вона далеко, вимкнена або має інший пароль")
            });
            let outcome = gateway.and_then(|gateway| join_at(gateway, &serial, &home, offset));
            if let Err(error) = done.send(outcome) {
                log::warn!("felicity join: nobody waits for the outcome: {error}");
            }
        });
        network
            .send(Command::Visit(Visit {
                network: visited,
                job,
            }))
            .map_err(|_| "мережа не відповідає".to_string())?;
        result
            .recv_timeout(VISIT)
            .map_err(|_| "батарея не відповіла вчасно".to_string())?
    }
}

/// On the battery's access point (`gateway`): makes sure it is the battery
/// asked for, then gives it the home network.
fn join_at(
    gateway: Ipv4Addr,
    serial: &str,
    home: &WifiCredentials,
    offset_min: i32,
) -> Result<(), String> {
    let mut stream = connect(gateway)?;
    let basic = felicity::ask(&mut stream, felicity::BASIC)?;
    let basic = felicity::basic(&basic).ok_or("це не батарея Felicity")?;
    if basic.wifi_serial != serial {
        return Err(format!("на зв'язку інша батарея: {}", basic.wifi_serial));
    }
    felicity::join(&mut stream, home.ssid(), home.password(), offset_min)?;
    log::info!("felicity {serial}: given the home network {}", home.ssid());
    // Lets the module take it before the connection goes.
    std::thread::sleep(Duration::from_secs(2));
    Ok(())
}

/// One reading at `address`, with what the battery says it is.
fn read_at(address: Ipv4Addr) -> Result<(Option<felicity::Basic>, Reading), String> {
    let mut stream = connect(address)?;
    let real = felicity::ask(&mut stream, felicity::REAL)?;
    let basic = felicity::basic(&real);
    let reading = felicity::reading(&real).ok_or("батарея надіслала дані без значень")?;
    Ok((basic, reading))
}

fn connect(address: Ipv4Addr) -> Result<TcpStream, String> {
    let to = SocketAddr::from((address, felicity::PORT));
    let stream = TcpStream::connect_timeout(&to, CONNECT).map_err(|e| format!("{address}: {e}"))?;
    stream
        .set_read_timeout(Some(ANSWER))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(ANSWER))
        .map_err(|e| e.to_string())?;
    Ok(stream)
}
