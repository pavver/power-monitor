//! A build for a board whose BMS is not known yet: on demand it searches,
//! asks each likely device which protocol it answers (power_core::bms), and
//! the page says which BMS that is and which feature reads it. Felicity
//! batteries, which talk Wi-Fi, are looked for too: on the air by their own
//! access point, and on the home network. Nothing is read or kept
//! connected. One thread owns the radio.

use std::sync::mpsc::Sender;
use std::sync::{Arc, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use esp32_nimble::BLEDevice;
use esp_idf_svc::hal::task::block_on;
#[cfg(notifier)]
use power_core::battery::Reading;
use power_core::bms::Found;

use super::ble::{identify_likely, scan};
use super::felicity_search;
use super::Source;
use crate::network::Command;
use crate::settings::Settings;
use crate::status::Status;
use crate::watched::Watched;

#[derive(Default)]
struct State {
    asked: bool,
    scanning: bool,
    found: Vec<Found>,
    felicity: Vec<power_core::felicity::Found>,
    /// A firmware update asked the thread to let go of the radio.
    stopping: bool,
    parked: bool,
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
    fn recent_reading(&self, _: Duration) -> Option<Reading> {
        None
    }

    /// For a firmware update: waits for a search to end, then shuts
    /// Bluetooth down, giving its memory back until the restart.
    fn stand_down(&self, limit: Duration) {
        self.update(|state| state.stopping = true);
        let state = self.lock();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |s| !s.parked)
            .unwrap_or_else(PoisonError::into_inner);
        let parked = state.parked;
        drop(state);
        if !parked {
            log::warn!("bms probe: the search did not stop, Bluetooth stays on");
            return;
        }
        if let Err(error) = BLEDevice::deinit() {
            log::warn!("bms probe: Bluetooth did not shut down: {error}");
        }
    }
}

impl Bms {
    pub fn start(settings: Arc<Settings>, status: Arc<Status>) -> anyhow::Result<Self> {
        let network = Arc::new(OnceLock::new());
        Watched::spawn(
            "bms",
            |shared| Self {
                shared,
                settings,
                status,
                network,
            },
            |bms| block_on(bms.run()),
        )
    }

    /// The network thread, for a fresh scan of the air.
    pub fn attach(&self, network: Sender<Command>) {
        if self.network.set(network).is_err() {
            log::warn!("bms probe: the network thread was attached already");
        }
    }

    /// What the page shows: the BMS screen of a build that reads none.
    pub fn view(&self) -> serde_json::Value {
        let state = self.lock();
        serde_json::json!({
            "probe": true,
            "bluetooth": true,
            "battery": null,
            "link": "off",
            "error": null,
            "device": null,
            "reading": null,
            "scanning": state.scanning || state.asked,
            "found": state.found.iter().map(Found::view)
                .chain(state.felicity.iter().map(|f| serde_json::json!(f)))
                .collect::<Vec<_>>(),
        })
    }

    /// Looks for devices nearby; the result shows up in `view`.
    pub fn scan(&self) -> Result<&'static str, String> {
        self.shared.ask_search(|state| state.asked = true)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared.lock()
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        self.shared.update(change);
    }

    async fn run(self) {
        while self.next_search() {
            let mut found =
                scan(|| crate::web::planned_restart(&self.settings, &self.status)).await;
            self.update(|state| state.found = found.clone());
            identify_likely(&mut found, || !self.lock().stopping).await;
            self.update(|state| state.found = found);
            let felicity = felicity_search::everywhere(&self.status, self.network.get());
            self.update(|state| {
                state.scanning = false;
                state.felicity = felicity;
            });
        }
        self.update(|state| state.parked = true);
    }

    /// Sleeps until a search is asked for; `false`: stop for good.
    fn next_search(&self) -> bool {
        let mut state = self.lock();
        loop {
            if state.stopping {
                return false;
            }
            if state.asked {
                state.asked = false;
                state.scanning = true;
                return true;
            }
            state = self
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}
