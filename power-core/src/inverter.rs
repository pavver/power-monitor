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
    pub counters: Counters,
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

#[cfg(test)]
mod tests;
