//! The inverter: the one of the `inverter` group this build has
//! (power_core::features), read through its register map (`map`); with
//! `inverter-auto` whichever answers (crate::inverter_search), kept in
//! NVS and searched for again once it stays silent `LOST` times. Its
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
use power_core::inverter_probe::{Model, BAUD};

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
/// Askings in a row without an answer after which an automatic build
/// searches again: a minute and a half. A build of one model never does.
#[cfg(feature = "inverter-auto")]
const LOST: Option<u32> = Some(9);
#[cfg(not(feature = "inverter-auto"))]
const LOST: Option<u32> = None;

/// The grid phases the inverter read reads: 0 while none is known.
#[cfg(feature = "mqtt")]
pub fn phases(settings: &Settings) -> u8 {
    known(settings).map_or(0, Model::phases)
}

/// The model this build reads, or the one found before.
#[cfg(not(feature = "inverter-auto"))]
fn known(_: &Settings) -> Option<Model> {
    Some(map::MAP.model)
}

#[cfg(feature = "inverter-auto")]
fn known(settings: &Settings) -> Option<Model> {
    settings
        .wired_inverter()
        .as_deref()
        .and_then(Model::of_feature)
}

#[cfg(not(feature = "inverter-auto"))]
fn map_of(_: Model) -> &'static map::Map {
    map::MAP
}

#[cfg(feature = "inverter-auto")]
fn map_of(model: Model) -> &'static map::Map {
    map::of(model)
}
#[derive(Default)]
struct State {
    /// The model read, once known.
    model: Option<Model>,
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
    pub fn start(mut uart: UART2<'static>, settings: Arc<Settings>) -> anyhow::Result<Self> {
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
            move |inverter| inverter.run(&mut uart, &settings),
        )
    }

    /// The last reading, unless it is too old to tell what goes on now.
    #[cfg(any(notifier, feature = "texts"))]
    pub fn recent(&self) -> Option<Reading> {
        let state = self.shared.lock();
        crate::watched::fresh(&state.reading, MAX_AGE)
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
            "model": state.model.map_or("Пошук інвертора", Model::title),
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "reading": reading,
        })
    }

    fn run(self, uart: &mut UART2<'static>, settings: &Settings) {
        let mut known = known(settings);
        loop {
            let model = match known {
                Some(model) => model,
                None => match self.search(uart, settings) {
                    Some(model) => model,
                    None => {
                        std::thread::sleep(POLL);
                        continue;
                    }
                },
            };
            self.shared.update(|state| state.model = Some(model));
            // SAFETY: the line, the only user of the UART, closes before
            // a search opens another.
            let uart = unsafe { uart.reborrow() };
            known = self.serve(uart, map_of(model), settings).then_some(model);
        }
    }

    /// Reads through `map` while its model answers; `false` once it
    /// stayed silent `LOST` times, or its line would not open.
    fn serve(&self, uart: UART2<'_>, map: &map::Map, settings: &Settings) -> bool {
        let mut line = match Line::open(uart, map.model.chip(), BAUD, "інвертор") {
            Ok(line) => line,
            Err(error) => {
                self.shared
                    .update(|state| state.error = Some(error.to_string()));
                // With one model built in, the search returns at once:
                // without a pause the thread would spin.
                std::thread::sleep(POLL);
                return false;
            }
        };
        let mut misses = 0;
        loop {
            let outcome = map.read(&mut line);
            misses = if outcome.is_ok() { 0 } else { misses + 1 };
            if LOST.is_some_and(|lost| misses >= lost) {
                return false;
            }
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

    /// Asks who is on the line; the model found is kept for a restart.
    #[cfg(feature = "inverter-auto")]
    fn search(&self, uart: &mut UART2<'static>, settings: &Settings) -> Option<Model> {
        use power_core::inverter_probe::Found;
        let outcome = crate::inverter_search::find(uart);
        let model = match outcome {
            Ok(Some(Found::Known { model, .. })) => Ok(model),
            Ok(Some(found @ Found::Unsupported(_))) => Err(found.text()),
            Ok(None) => Err("на лінії відповіло щось, що не схоже на відомий інвертор".into()),
            Err(error) => Err(error),
        };
        match model {
            Ok(model) => {
                if let Err(e) = settings.save_wired_inverter(model.feature()) {
                    log::warn!("inverter: the model found not kept: {e}");
                }
                Some(model)
            }
            Err(error) => {
                self.shared.update(|state| {
                    state.model = None;
                    state.error = Some(error);
                });
                None
            }
        }
    }

    /// A build of one model never searches: it knows its model.
    #[cfg(not(feature = "inverter-auto"))]
    fn search(&self, _: &mut UART2<'static>, _: &Settings) -> Option<Model> {
        Some(map::MAP.model)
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
        let metered = reading.counters.is_none();
        if metered {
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
                // The day starts from the meter as it is now: a restart
                // must not bring back an older one, behind that start.
                if metered {
                    self.meter_kept = Some(now);
                    keep.meter = Some(counters);
                }
            }
        }
        self.reading = Some((now, reading));
        self.error = None;
        keep
    }
}
