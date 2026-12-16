//! The inverter: the one of the `inverter` group this build has
//! (power_core::features), read through its register map (`map`). Its
//! thread asks the inverter every `POLL` and keeps the last reading
//! (power_core::inverter) for the page, the messages and the daily
//! report; for an inverter that counts no energy, a `Meter` counts it
//! from the readings (from zero at each start, for now).

use std::sync::Arc;
use std::time::{Duration, Instant};

use esp_idf_svc::hal::uart::UART2;
use power_core::inverter::{Meter, Reading};

use crate::pins::Serial;
use crate::serial::Line;
use crate::watched::Watched;

mod map;

/// How often the inverter is asked.
const POLL: Duration = Duration::from_secs(10);
#[derive(Default)]
struct State {
    reading: Option<(Instant, Reading)>,
    meter: Meter,
    /// Why the last asking failed; `None` after one that worked.
    error: Option<String>,
}

#[derive(Clone)]
pub struct Inverter {
    shared: Arc<Watched<State>>,
}

impl Inverter {
    pub fn start(uart: UART2<'static>, pins: Serial) -> anyhow::Result<Self> {
        let line = Line::open(uart, pins)?;
        Watched::spawn(
            "inverter",
            |shared| Self { shared },
            move |inverter| inverter.run(line),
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
            "model": map::MAP.model,
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "reading": reading,
        })
    }

    fn run(self, mut line: Line) {
        loop {
            let outcome = map::MAP.read(&mut line);
            self.shared.update(|state| match outcome {
                Ok(reading) => state.took(reading),
                Err(error) => state.error = Some(error),
            });
            std::thread::sleep(POLL);
        }
    }
}

impl State {
    /// A new reading; its energy counted by the meter if it has no counters.
    fn took(&mut self, mut reading: Reading) {
        let now = Instant::now();
        if reading.counters.is_none() {
            if let Some((at, _)) = &self.reading {
                let ms = now.duration_since(*at).as_millis();
                self.meter
                    .add(&reading, u64::try_from(ms).unwrap_or(u64::MAX));
            }
            reading.counters = Some(self.meter.counters());
        }
        self.reading = Some((now, reading));
        self.error = None;
    }
}
