//! An inverter as its driver reports it, whichever inverter that is: the
//! power flowing at one moment and the energy counted since it was made.
//! Flows are signed from the house's side: plus is what comes in.

use serde::Serialize;

/// One moment of an inverter. What a model does not report is `None` or
/// empty, so the page and the messages leave it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reading {
    /// From the panels, all strings together.
    pub solar_w: u32,
    /// From the grid: plus bought, minus sold.
    pub grid_w: i32,
    /// What the house takes.
    pub load_w: i32,
    /// Out of the battery: plus discharging, minus charging.
    pub battery_w: i32,
    pub battery_soc: Option<u8>,
    pub battery_mv: Option<u32>,
    /// Out of the battery, like `battery_w`.
    pub battery_ma: Option<i32>,
    /// The grid's voltage on each phase, in tenths of a volt: zero is no
    /// grid on that phase.
    pub grid_phase_dv: Vec<u32>,
    /// From the grid on each phase, like `grid_w`.
    pub grid_phase_w: Vec<i32>,
    /// The inverter's own, in tenths of a degree.
    pub temperature_dc: Option<i32>,
    /// The inverter's own lifetime counters; `None` from one that keeps
    /// none (or not each way), whose energy a `Meter` counts instead.
    pub counters: Option<Counters>,
}

/// Energy since the inverter was made, each way, in watt-hours. Two of
/// them make the energy of the time between (`since`), however long and
/// across midnight, when daily counters start again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counters {
    pub solar_wh: u64,
    pub bought_wh: u64,
    pub sold_wh: u64,
    pub charged_wh: u64,
    pub discharged_wh: u64,
    pub load_wh: u64,
}

impl Counters {
    /// As kept: the six numbers in Wh, comma-separated.
    pub fn to_text(&self) -> String {
        format!(
            "{},{},{},{},{},{}",
            self.solar_wh,
            self.bought_wh,
            self.sold_wh,
            self.charged_wh,
            self.discharged_wh,
            self.load_wh
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        let numbers: Vec<u64> = text
            .split(',')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        let [solar_wh, bought_wh, sold_wh, charged_wh, discharged_wh, load_wh] = numbers[..] else {
            return None;
        };
        Some(Self {
            solar_wh,
            bought_wh,
            sold_wh,
            charged_wh,
            discharged_wh,
            load_wh,
        })
    }

    /// The energy from `earlier` to these; `None` if any counter went back
    /// (an inverter reset or replaced): that time has no honest energy.
    pub fn since(&self, earlier: &Counters) -> Option<Counters> {
        Some(Counters {
            solar_wh: self.solar_wh.checked_sub(earlier.solar_wh)?,
            bought_wh: self.bought_wh.checked_sub(earlier.bought_wh)?,
            sold_wh: self.sold_wh.checked_sub(earlier.sold_wh)?,
            charged_wh: self.charged_wh.checked_sub(earlier.charged_wh)?,
            discharged_wh: self.discharged_wh.checked_sub(earlier.discharged_wh)?,
            load_wh: self.load_wh.checked_sub(earlier.load_wh)?,
        })
    }
}

/// Readings further apart than this say nothing of the time between.
pub const GAP_MS: u64 = 60_000;
const MS_PER_HOUR: u64 = 3_600_000;

/// Energy counted from the flows of readings taken one after another, for
/// an inverter that counts none itself. It keeps watt-milliseconds, so
/// readings every few seconds lose nothing to rounding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meter {
    solar: u64,
    bought: u64,
    sold: u64,
    charged: u64,
    discharged: u64,
    load: u64,
}

/// A signed flow as what comes in and what goes out.
fn ways(w: i32) -> (u32, u32) {
    (w.max(0).unsigned_abs(), w.min(0).unsigned_abs())
}

impl From<Counters> for Meter {
    /// Going on from counters kept before a restart.
    fn from(saved: Counters) -> Self {
        let ms = |wh: u64| wh * MS_PER_HOUR;
        Self {
            solar: ms(saved.solar_wh),
            bought: ms(saved.bought_wh),
            sold: ms(saved.sold_wh),
            charged: ms(saved.charged_wh),
            discharged: ms(saved.discharged_wh),
            load: ms(saved.load_wh),
        }
    }
}

impl Meter {
    /// `reading`'s flows held for `ms` since the one before; nothing if
    /// that is longer than `GAP_MS`.
    pub fn add(&mut self, reading: &Reading, ms: u64) {
        if ms > GAP_MS {
            return;
        }
        let held = |w: u32| u64::from(w) * ms;
        let (bought, sold) = ways(reading.grid_w);
        let (discharged, charged) = ways(reading.battery_w);
        self.solar += held(reading.solar_w);
        self.bought += held(bought);
        self.sold += held(sold);
        self.charged += held(charged);
        self.discharged += held(discharged);
        self.load += held(ways(reading.load_w).0);
    }

    pub fn counters(&self) -> Counters {
        let wh = |wms: u64| wms / MS_PER_HOUR;
        Counters {
            solar_wh: wh(self.solar),
            bought_wh: wh(self.bought),
            sold_wh: wh(self.sold),
            charged_wh: wh(self.charged),
            discharged_wh: wh(self.discharged),
            load_wh: wh(self.load),
        }
    }
}

#[cfg(test)]
mod tests;
