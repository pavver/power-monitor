//! The inverter: the one of the `inverter` group this build has
//! (power_core::features), read through its register map (`map`). Its
//! thread asks the inverter every `POLL` and keeps the last reading
//! (power_core::inverter) for the page, the messages and the daily
//! report; for an inverter that counts no energy, a `Meter` counts it
//! from the readings. Its days (power_core::days) and the meter are kept
//! in NVS: the days when a new one begins, the meter every `KEEP_METER`
//! (a restart loses at most that much of what it counted).

use std::sync::Arc;
use std::time::{Duration, Instant};

use esp_idf_svc::hal::uart::UART2;
use power_core::days::Days;
#[cfg(any(notifier, feature = "texts"))]
use power_core::days::Finished;
use power_core::inverter::{Counters, Meter, Reading};
use power_core::inverter_probe::BAUD;

use crate::serial::Line;
use crate::settings::Settings;
use crate::watched::Watched;

mod map;

/// How often the inverter is asked.
const POLL: Duration = Duration::from_secs(10);
const KEEP_METER: Duration = Duration::from_secs(15 * 60);
/// A reading older than this is no longer what the inverter does: six
/// askings in a row failed.
#[cfg(any(notifier, feature = "texts"))]
const MAX_AGE: Duration = Duration::from_secs(60);
/// The grid phases this build's inverter reads.
#[cfg(feature = "mqtt")]
pub const PHASES: u8 = map::MAP.phases;
#[derive(Default)]
struct State {
    reading: Option<(Instant, Reading)>,
    meter: Meter,
    /// When the meter was last kept.
    meter_kept: Option<Instant>,
    days: Days,
    /// Why the last asking failed; `None` after one that worked.
    error: Option<String>,
}

#[derive(Clone)]
pub struct Inverter {
    shared: Arc<Watched<State>>,
}

impl Inverter {
    pub fn start(uart: UART2<'static>, settings: Arc<Settings>) -> anyhow::Result<Self> {
        let line = Line::open(uart, map::MAP.model.chip(), BAUD, "інвертор")?;
        let meter = settings.inverter_meter().map(Meter::from);
        let days = settings.inverter_days();
        Watched::spawn(
            "inverter",
            |shared| {
                shared.update(|state: &mut State| {
                    state.meter = meter.unwrap_or_default();
                    state.days = days;
                });
                Self { shared }
            },
            move |inverter| inverter.run(line, &settings),
        )
    }

    /// The last reading, unless it is too old to tell what goes on now.
    #[cfg(any(notifier, feature = "texts"))]
    pub fn recent(&self) -> Option<Reading> {
        let state = self.shared.lock();
        let (at, reading) = state.reading.as_ref()?;
        (at.elapsed() <= MAX_AGE).then(|| reading.clone())
    }

    /// The day before's energy, when it was watched whole.
    #[cfg(any(notifier, feature = "texts"))]
    pub fn yesterday(&self) -> Option<Finished> {
        self.shared.lock().days.yesterday
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let state = self.shared.lock();
        let reading = state.reading.as_ref().map(|(at, reading)| {
            serde_json::json!({ "age_s": at.elapsed().as_secs(), "values": reading })
        });
        let linked = state.error.is_none() && state.reading.is_some();
        serde_json::json!({
            "model": map::MAP.model.title(),
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "reading": reading,
        })
    }

    fn run(self, mut line: Line<'static>, settings: &Settings) {
        loop {
            let outcome = map::MAP.read(&mut line);
            let mut keep = Keep::default();
            self.shared.update(|state| match outcome {
                Ok(reading) => keep = state.took(reading),
                Err(error) => state.error = Some(error),
            });
            // Written out of the lock: the page and the notifier read on.
            if let Some(days) = keep.days {
                if let Err(e) = settings.save_inverter_days(&days) {
                    log::warn!("inverter: days not kept: {e}");
                }
            }
            if let Some(counters) = keep.meter {
                if let Err(e) = settings.save_inverter_meter(&counters) {
                    log::warn!("inverter: meter not kept: {e}");
                }
            }
            std::thread::sleep(POLL);
        }
    }
}

/// What a reading brought that NVS should keep.
#[derive(Default)]
struct Keep {
    days: Option<Days>,
    meter: Option<Counters>,
}

impl State {
    /// A new reading; its energy counted by the meter if it has no counters,
    /// and its counters into the days once the clock is set.
    fn took(&mut self, mut reading: Reading) -> Keep {
        let now = Instant::now();
        let mut keep = Keep::default();
        if reading.counters.is_none() {
            if let Some((at, _)) = &self.reading {
                let ms = now.duration_since(*at).as_millis();
                self.meter
                    .add(&reading, u64::try_from(ms).unwrap_or(u64::MAX));
            }
            reading.counters = Some(self.meter.counters());
            if self
                .meter_kept
                .is_none_or(|at| now.duration_since(at) >= KEEP_METER)
            {
                self.meter_kept = Some(now);
                keep.meter = reading.counters;
            }
        }
        if let (Some(counters), Some(local)) = (reading.counters, crate::clock::local()) {
            if self.days.take(counters, local) {
                keep.days = Some(self.days);
            }
        }
        self.reading = Some((now, reading));
        self.error = None;
        keep
    }
}
