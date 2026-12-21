//! The `inverter-probe` build's inverter: instead of reading one, it asks
//! the line's two chips every `POLL` who answers (power_core::inverter_probe) and
//! tells the page which feature reads it. The same face as the reading
//! one, so the rest of the firmware does not tell them apart; it never
//! has a reading.

use std::sync::Arc;
use std::time::Duration;

use esp_idf_svc::hal::uart::UART2;
#[cfg(any(notifier, feature = "texts"))]
use power_core::days::Finished;
#[cfg(any(notifier, feature = "texts"))]
use power_core::inverter::Reading;
use power_core::inverter_probe::Found;

use crate::settings::Settings;
use crate::watched::Watched;

const POLL: Duration = Duration::from_secs(10);
/// Nothing is read, so nothing goes to Home Assistant.
#[cfg(feature = "mqtt")]
pub fn phases(_: &Settings) -> u8 {
    0
}

#[derive(Default)]
struct State {
    /// What answered last; `None` while nothing known did.
    found: Option<Found>,
    /// Why the last search failed; `None` after one that got an answer.
    error: Option<String>,
    searched: bool,
}

#[derive(Clone)]
pub struct Inverter {
    shared: Arc<Watched<State>>,
}

impl Inverter {
    /// Keeps nothing in `_settings`: a search has no energy to keep.
    pub fn start(mut uart: UART2<'static>, _settings: Arc<Settings>) -> anyhow::Result<Self> {
        Watched::spawn(
            "inverter",
            |shared| Self { shared },
            move |inverter| inverter.run(&mut uart),
        )
    }

    #[cfg(any(notifier, feature = "texts"))]
    pub fn recent(&self) -> Option<Reading> {
        None
    }

    #[cfg(any(notifier, feature = "texts"))]
    pub fn yesterday(&self) -> Option<Finished> {
        None
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let state = self.shared.lock();
        let link = match (&state.found, &state.error) {
            (Some(_), _) => "connected",
            (None, Some(_)) => "failed",
            (None, None) => "connecting",
        };
        serde_json::json!({
            "model": "Пошук інвертора",
            "link": link,
            "error": state.error,
            "found": state.found.as_ref().map(Found::text),
            "searched": state.searched,
            "reading": null,
        })
    }

    fn run(self, uart: &mut UART2<'static>) {
        loop {
            let outcome = crate::inverter_search::find(uart);
            self.shared.update(|state| {
                state.searched = true;
                match outcome {
                    Ok(found) => {
                        state.found = found;
                        state.error = None;
                    }
                    Err(error) => {
                        state.found = None;
                        state.error = Some(error);
                    }
                }
            });
            std::thread::sleep(POLL);
        }
    }
}
