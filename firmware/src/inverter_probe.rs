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
use power_core::inverter_probe::{self, Found, Model, ASKED, BAUD, UNIT};
use power_core::serial::Chip;

use crate::serial::Line;
use crate::settings::Settings;
use crate::watched::Watched;

const POLL: Duration = Duration::from_secs(10);
/// Between the questions: Anenji wants 200 ms.
const GAP: Duration = Duration::from_millis(200);
/// Nothing is read, so nothing goes to Home Assistant.
#[cfg(feature = "mqtt")]
pub const PHASES: u8 = 0;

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
    pub fn start(uart: UART2<'static>, _settings: Arc<Settings>) -> anyhow::Result<Self> {
        Watched::spawn(
            "inverter",
            |shared| Self { shared },
            move |inverter| inverter.run(uart),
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

    fn run(self, mut uart: UART2<'static>) {
        loop {
            let outcome = find(&mut uart);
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

/// Asks Deye's question through RS485, then Anenji's through RS232: what
/// answered, `Ok(None)` if something answered but not as a known
/// inverter, `Err` if nothing did.
fn find(uart: &mut UART2<'static>) -> Result<Option<Found>, String> {
    let [(deye_start, deye_count), (anenji_start, anenji_count)] = ASKED;
    let deye = ask(uart, Model::Deye3p.chip(), deye_start, deye_count);
    if let Some(found) = deye.as_deref().ok().and_then(inverter_probe::deye) {
        return Ok(Some(found));
    }
    std::thread::sleep(GAP);
    let anenji = ask(uart, Model::Anenji6k.chip(), anenji_start, anenji_count);
    if let Some(found) = anenji.as_deref().ok().and_then(inverter_probe::anenji) {
        return Ok(Some(found));
    }
    match (deye, anenji) {
        (Err(error), Err(_)) => Err(error),
        _ => Ok(None),
    }
}

/// One question through `chip`, its line open only while it is asked.
fn ask(uart: &mut UART2<'static>, chip: Chip, start: u16, count: u16) -> Result<Vec<u16>, String> {
    // SAFETY: the line, the only user of the UART, is dropped before the
    // next one opens.
    let uart = unsafe { uart.reborrow() };
    let mut line = Line::open(uart, chip, BAUD, "інвертор").map_err(|e| e.to_string())?;
    line.holding(UNIT, start, count)
}
