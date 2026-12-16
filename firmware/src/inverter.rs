//! The inverter: the one driver of the `inverter` group this build has
//! (power_core::features). Its thread asks the inverter every `POLL` and
//! keeps the last reading (power_core::inverter) for the page, the
//! messages and the daily report.

use std::sync::Arc;
use std::time::{Duration, Instant};

use esp_idf_svc::hal::uart::UART2;
use power_core::inverter::Reading;

use crate::pins::Rs485;
use crate::rs485::Bus;
use crate::watched::Watched;

#[cfg(feature = "inverter-deye-3p")]
mod deye;

/// How often the inverter is asked.
const POLL: Duration = Duration::from_secs(10);
#[derive(Default)]
struct State {
    reading: Option<(Instant, Reading)>,
    /// Why the last asking failed; `None` after one that worked.
    error: Option<String>,
}

#[derive(Clone)]
pub struct Inverter {
    shared: Arc<Watched<State>>,
}

impl Inverter {
    pub fn start(uart: UART2<'static>, pins: Rs485) -> anyhow::Result<Self> {
        let bus = Bus::open(uart, pins)?;
        Watched::spawn(
            "inverter",
            |shared| Self { shared },
            move |inverter| inverter.run(bus),
        )
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let state = self.shared.lock();
        let reading = state.reading.as_ref().map(|(at, reading)| {
            serde_json::json!({ "age_s": at.elapsed().as_secs(), "values": reading })
        });
        let linked = state.error.is_none() && state.reading.is_some();
        serde_json::json!({
            "model": deye::MODEL,
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "reading": reading,
        })
    }

    fn run(self, mut bus: Bus) {
        loop {
            let outcome = deye::read(&mut bus);
            self.shared.update(|state| match outcome {
                Ok(reading) => {
                    state.reading = Some((Instant::now(), reading));
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            });
            std::thread::sleep(POLL);
        }
    }
}
