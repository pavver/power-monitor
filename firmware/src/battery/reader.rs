//! A BMS over Bluetooth LE, kept connected while one is saved: its values
//! come about once a second, so a message takes the last ones and never
//! waits for the BMS. One thread owns the radio link; everyone else talks
//! to it through `Bms`. The Bluetooth stack starts on first demand. What
//! is said on the link is the `Driver`'s: JK's or ANT's.

use std::marker::PhantomData;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use esp32_nimble::{BLEClient, BLEDevice};
use esp_idf_svc::hal::task::block_on;
use power_core::battery::{DeviceInfo, Reading};
use power_core::bms::Found;
use power_core::settings::Battery;
use power_core::startup::Step;
use serde::Serialize;

use super::ble::{disconnect, identify_likely, scan, within};
use super::Source;
use crate::settings::Settings;
use crate::status::Status;
use crate::watched::Watched;

/// What one kind of BMS says on the link.
pub(crate) trait Driver: 'static {
    /// What an open link keeps between readings.
    type Link;

    /// Connects to `battery` and gets it talking; what it says it is, if
    /// it says.
    async fn open(
        client: &mut BLEClient,
        battery: &Battery,
    ) -> Result<(Self::Link, Option<DeviceInfo>), String>;

    /// The next reading, within about `ANSWER`; `None`: the BMS ended its
    /// stream, and a fresh connection starts it again.
    async fn next(client: &mut BLEClient, link: &mut Self::Link)
        -> Result<Option<Reading>, String>;
}

/// A BMS answers a request, and streams its values, within about a second.
pub(crate) const ANSWER: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
/// Connecting (up to 30 s) and the first answers. NimBLE waits for some
/// replies with no limit of its own, e.g. the MTU exchange of a BMS that
/// stopped answering.
const SETUP: Duration = Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
enum Link {
    #[default]
    Off,
    Connecting,
    Connected,
    Failed,
}

#[derive(Default)]
struct State {
    scan_asked: bool,
    scanning: bool,
    found: Vec<Found>,
    link: Link,
    error: Option<String>,
    device: Option<DeviceInfo>,
    reading: Option<(Instant, Reading)>,
    radio: Radio,
}

/// A firmware update takes Bluetooth's memory: the reader lets go of the
/// BMS and parks for good, then the stack is shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Radio {
    #[default]
    Running,
    Asked,
    Parked,
}

enum Job {
    Scan,
    Read(Battery),
}

pub struct Bms<D> {
    shared: Arc<Watched<State>>,
    settings: Arc<Settings>,
    status: Arc<Status>,
    /// Whether this start kept Bluetooth (see `keep_bluetooth`).
    bluetooth: bool,
    driver: PhantomData<fn() -> D>,
}

impl<D> Clone for Bms<D> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            settings: self.settings.clone(),
            status: self.status.clone(),
            bluetooth: self.bluetooth,
            driver: PhantomData,
        }
    }
}

impl<D: Driver> Source for Bms<D> {
    /// The last values read of the saved BMS, if not older than `max_age`.
    #[cfg(notifier)]
    fn recent_reading(&self, max_age: Duration) -> Option<Reading> {
        self.settings.battery()?;
        let state = self.lock();
        let (at, reading) = state.reading.as_ref()?;
        (at.elapsed() <= max_age).then(|| reading.clone())
    }

    /// A BMS that is out of reach, or busy with another client, holds the
    /// link in `connect` for up to 30 s; nothing else gets the radio then.
    /// For a firmware update: lets go of the BMS and shuts Bluetooth down,
    /// giving its memory back until the restart. A reader that does not
    /// stop within `limit` keeps the radio: shutting it under them would crash.
    fn stand_down(&self, limit: Duration) {
        if !self.bluetooth {
            return;
        }
        self.update(|state| state.radio = Radio::Asked);
        self.stop_connecting();
        let state = self.lock();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |s| s.radio != Radio::Parked)
            .unwrap_or_else(PoisonError::into_inner);
        let parked = state.radio == Radio::Parked;
        drop(state);
        if !parked {
            log::warn!("bms: the reader did not stop, Bluetooth stays on");
            return;
        }
        match BLEDevice::deinit() {
            Ok(()) => log::info!("bms: Bluetooth shut down for the update"),
            Err(error) => log::warn!("bms: Bluetooth did not shut down: {error}"),
        }
    }
}

/// Bluetooth runs only for a saved BMS or a search for one. Its memory is
/// not given back to the heap when it does not: on this ESP32 the released
/// controller memory was still written to (Wi-Fi coexistence state lives
/// there), and the heap blocks placed over it, the network thread's among
/// them, were corrupted. A device with a BMS never released it either.
fn keep_bluetooth(settings: &Settings) -> anyhow::Result<bool> {
    Ok(settings.battery().is_some() || settings.take_bluetooth_once()?)
}

impl<D: Driver> Bms<D> {
    /// Without Bluetooth kept (see `keep_bluetooth`) nothing is ever read:
    /// a search needs a restart.
    pub fn start(settings: Arc<Settings>, status: Arc<Status>) -> anyhow::Result<Self> {
        let bluetooth = keep_bluetooth(&settings)?;
        let shared = Arc::new(Watched::new());
        let bms = Self {
            shared,
            settings,
            status,
            bluetooth,
            driver: PhantomData,
        };
        if bluetooth {
            let worker = bms.clone();
            crate::tasks::spawn("bms", 6 * 1024, move || block_on(worker.run()))?;
        }
        Ok(bms)
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let battery = self.settings.battery();
        let state = self.lock();
        let reading = state.reading.as_ref().map(|(at, reading)| {
            serde_json::json!({
                "age_s": at.elapsed().as_secs(),
                "values": reading.values().into_iter().collect::<std::collections::BTreeMap<_, _>>(),
            })
        });
        serde_json::json!({
            "battery": battery.map(|b| serde_json::json!({ "name": b.name, "address": b.address_text() })),
            "bluetooth": self.bluetooth,
            "link": state.link,
            "error": state.error,
            "device": state.device,
            "reading": reading,
            "scanning": state.scanning || state.scan_asked,
            "found": state.found.iter().map(Found::view).collect::<Vec<_>>(),
        })
    }

    /// Looks for devices nearby; the result shows up in `view`. Without
    /// Bluetooth (see `keep_bluetooth`) the device restarts with it first.
    pub fn scan(&self) -> Result<&'static str, String> {
        if !self.bluetooth {
            self.settings
                .ask_bluetooth_once()
                .map_err(|e| e.to_string())?;
            crate::web::planned_restart(&self.settings, &self.status);
            return Ok("restarting");
        }
        self.update(|state| state.scan_asked = true);
        self.stop_connecting();
        Ok("scanning")
    }

    /// The saved BMS changed: what was read belongs to the old one. The
    /// link shows what comes next, not what the old session still holds.
    pub fn forget(&self) {
        self.stop_connecting();
        let link = if self.settings.battery().is_some() {
            Link::Connecting
        } else {
            Link::Off
        };
        self.update(|state| {
            state.device = None;
            state.reading = None;
            state.error = None;
            state.link = link;
        });
    }

    fn stop_connecting(&self) {
        if self.lock().link == Link::Connecting {
            // SAFETY: NimBLE takes its own lock; the stack is up while a
            // connection is attempted. Without one it only returns an error.
            unsafe { esp_idf_svc::sys::ble_gap_conn_cancel() };
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared.lock()
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        self.shared.update(change);
    }

    async fn run(self) {
        loop {
            match self.next_job() {
                Job::Scan => {
                    let mut found = scan(|| self.restart_with_bluetooth()).await;
                    // The list shows while each likely one is asked what it is.
                    self.update(|state| state.found = found.clone());
                    identify_likely(&mut found, || self.lock().radio == Radio::Running).await;
                    self.update(|state| {
                        state.scanning = false;
                        state.found = found;
                    });
                }
                Job::Read(battery) => {
                    // After Wi-Fi: the two do not start on the radio together.
                    self.status.startup().wait_for(Step::Bms);
                    // A fresh client each time: one keeps the services it
                    // found, even an empty list from a discovery cut short.
                    // On the heap: the stack calls back into it by address.
                    let mut client = Box::new(BLEDevice::take().new_client());
                    if !self.session(&mut client, &battery).await {
                        // A late call from the stack must find it still there.
                        log::warn!("bms: the stack still holds the link, its client is kept");
                        Box::leak(client);
                    }
                }
            }
        }
    }

    /// Sleeps until there is something to do.
    fn next_job(&self) -> Job {
        let mut state = self.lock();
        loop {
            if state.radio != Radio::Running {
                // Parked until the restart: the stack goes away under it.
                state.radio = Radio::Parked;
                state.link = Link::Off;
                self.shared.changed.notify_all();
                loop {
                    state = self
                        .shared
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            if state.scan_asked {
                state.scan_asked = false;
                state.scanning = true;
                return Job::Scan;
            }
            // A saved BMS is kept connected; saving one wakes this up.
            if let Some(battery) = self.settings.battery() {
                return Job::Read(battery);
            }
            state.link = Link::Off;
            state = self
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether the link should stay up for `battery`.
    fn keep(&self, battery: &Battery) -> bool {
        let state = self.lock();
        state.radio == Radio::Running && !state.scan_asked && self.is_saved(battery)
    }

    /// `false`: the stack did not let go of the client (see `disconnect`).
    async fn session(&self, client: &mut BLEClient, battery: &Battery) -> bool {
        self.update(|state| {
            state.link = Link::Connecting;
            state.error = None;
        });
        let result = self.serve(client, battery).await;
        let released = disconnect(client);
        if let Err(error) = &result {
            log::warn!("bms {}: {error}", battery.address_text());
        }
        match result {
            // A BMS forgotten, or put aside for a search, has not failed.
            Err(error) if self.keep(battery) => {
                self.update(|state| {
                    state.link = Link::Failed;
                    state.error = Some(error);
                });
                // Not straight back at a BMS that is out of reach; a search
                // or another BMS chosen does not wait.
                let state = self.lock();
                let same = || self.is_saved(battery);
                drop(
                    self.shared
                        .changed
                        .wait_timeout_while(state, RETRY, |s| {
                            s.radio == Radio::Running && !s.scan_asked && same()
                        })
                        .unwrap_or_else(PoisonError::into_inner),
                );
            }
            // Another BMS chosen: `forget` has set the link for it already.
            _ if !self.is_saved(battery) => {}
            _ => self.update(|state| state.link = Link::Off),
        }
        released
    }

    /// Bluetooth is stuck: a restart with it on, so a search works again.
    fn restart_with_bluetooth(&self) {
        if let Err(error) = self.settings.ask_bluetooth_once() {
            log::error!("bms: asking for Bluetooth after the restart: {error}");
        }
        crate::web::planned_restart(&self.settings, &self.status);
    }

    async fn serve(&self, client: &mut BLEClient, battery: &Battery) -> Result<(), String> {
        if !self.keep(battery) {
            return Ok(());
        }
        match self.connect(client, battery).await? {
            Some(link) => self.stream(client, battery, link).await,
            None => Ok(()),
        }
    }

    /// Opens the link and shows the BMS on the page; `None` when the BMS
    /// was forgotten meanwhile.
    async fn connect(
        &self,
        client: &mut BLEClient,
        battery: &Battery,
    ) -> Result<Option<D::Link>, String> {
        let (link, device) = within(SETUP, D::open(client, battery))
            .await
            .ok_or("BMS не відповіла вчасно")??;
        if let Some(device) = &device {
            log::info!(
                "bms: {} hw {} sw {}",
                device.model,
                device.hardware,
                device.software
            );
        }
        {
            let mut state = self.lock();
            if !self.is_saved(battery) {
                return Ok(None);
            }
            state.device = device;
            state.link = Link::Connected;
        }
        self.shared.changed.notify_all();
        Ok(Some(link))
    }

    /// Keeps each reading the BMS gives, about once a second, while this
    /// BMS is wanted.
    async fn stream(
        &self,
        client: &mut BLEClient,
        battery: &Battery,
        mut link: D::Link,
    ) -> Result<(), String> {
        while self.keep(battery) {
            if !client.connected() {
                return Err("з'єднання обірвалось".into());
            }
            let Some(reading) = D::next(client, &mut link).await? else {
                // Some BMS (JK 19.13) end the stream after half a minute
                // and ignore a new request; a fresh connection starts it again.
                log::info!("bms {}: stream ended, reconnecting", battery.address_text());
                return Ok(());
            };
            if !self.keep_reading(battery, reading) {
                break;
            }
        }
        Ok(())
    }

    /// Keeps `reading` unless the BMS was forgotten meanwhile, checked under
    /// the lock: a forgotten one has its say no more.
    fn keep_reading(&self, battery: &Battery, reading: Reading) -> bool {
        let mut state = self.lock();
        if !self.is_saved(battery) {
            return false;
        }
        state.reading = Some((Instant::now(), reading));
        drop(state);
        self.status.startup().done(Step::Bms);
        self.shared.changed.notify_all();
        true
    }

    /// Whether `battery` is still the one saved.
    fn is_saved(&self, battery: &Battery) -> bool {
        self.settings.battery().as_ref() == Some(battery)
    }
}
