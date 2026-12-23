//! Deye hybrid inverters over Modbus RTU: the registers read and the
//! reading they make. Holding registers, unit 1 unless set otherwise on
//! the inverter. The 3-phase and the single-phase models keep different
//! maps: two features.

use crate::inverter::Counters;
use crate::modbus::Registers;

/// 32-bit counters of tenths of a kilowatt-hour, low word at `low` and
/// high at `high`, in Wh.
fn energy(registers: &Registers, low: u16, high: u16) -> Option<u64> {
    let tenths = u32::from(registers.word(low)?) | u32::from(registers.word(high)?) << 16;
    Some(u64::from(tenths) * 100)
}

/// The six counters, each `(low, high)`: solar, bought, sold, charged,
/// discharged, load.
fn counters(registers: &Registers, at: [(u16, u16); 6]) -> Option<Counters> {
    let [solar, bought, sold, charged, discharged, load] =
        at.map(|(low, high)| energy(registers, low, high));
    Some(Counters {
        solar_wh: solar?,
        bought_wh: bought?,
        sold_wh: sold?,
        charged_wh: charged?,
        discharged_wh: discharged?,
        load_wh: load?,
    })
}

/// The battery as both maps keep it.
struct Battery {
    /// Plus is discharge, as the reading has it.
    w: i32,
    soc: Option<u8>,
    mv: u32,
    ma: i32,
}

/// From its power, charge, voltage (10 mV) and current (10 mA) registers.
fn battery(registers: &Registers, [power, soc, volts, amps]: [u16; 4]) -> Option<Battery> {
    Some(Battery {
        w: registers.signed(power)?,
        soc: u8::try_from(registers.word(soc)?)
            .ok()
            .filter(|soc| *soc <= 100),
        mv: u32::from(registers.word(volts)?) * 10,
        ma: registers.signed(amps)? * 10,
    })
}

/// Temperatures are kept as tenths of a degree plus 1000.
fn temperature(registers: &Registers, address: u16) -> Option<i32> {
    Some(i32::from(registers.word(address)?) - 1_000)
}

/// 3-phase models (SUN-…-SG0xLP3/HP3): Deye's "Modbus address list" for
/// them, one map for all.
pub mod three {
    use super::{battery, counters, temperature};
    use crate::inverter::Reading;
    use crate::modbus::Registers;

    /// The holding registers read, as `(start, count)`: the energy counters
    /// and temperature, the battery and the grid, the load and the panels.
    pub const BLOCKS: [(u16, u16); 3] = [(500, 42), (586, 40), (650, 34)];

    /// The reading from the answers to `BLOCKS`, in their order; `None` if
    /// any is missing or short.
    pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
        let registers = Registers::new(&BLOCKS, blocks);
        let word = |address| registers.word(address);
        let signed = |address| registers.signed(address);
        let phases = |first: u16| first..first + 3;
        let battery = battery(&registers, [590, 588, 587, 591])?;
        // Each a 32-bit counter, the low word first.
        let at = |low: u16| (low, low + 1);
        let counters = counters(&registers, [534, 522, 524, 516, 518, 527].map(at))?;
        Some(Reading {
            solar_w: (672..=675)
                .map(|a| word(a).map(u32::from))
                .sum::<Option<u32>>()?,
            grid_w: signed(625)?,
            load_w: signed(653)?,
            battery_w: battery.w,
            battery_soc: battery.soc,
            battery_mv: Some(battery.mv),
            battery_ma: Some(battery.ma),
            grid_phase_dv: phases(598)
                .map(|a| word(a).map(u32::from))
                .collect::<Option<_>>()?,
            grid_phase_w: phases(622).map(signed).collect::<Option<_>>()?,
            temperature_dc: Some(temperature(&registers, 541)?),
            counters: Some(counters),
        })
    }
}

/// Single-phase hybrid models (SUN-…-SG0xLP1): the map the solarman
/// integration's deye_hybrid definition reads, not yet checked on one.
pub mod one {
    use super::{battery, counters, temperature};
    use crate::inverter::Reading;
    use crate::modbus::Registers;

    /// The energy counters and temperatures with the panels' strings, then
    /// the grid, the load and the battery.
    pub const BLOCKS: [(u16, u16); 2] = [(59, 54), (150, 42)];

    /// The reading from the answers to `BLOCKS`, in their order; `None` if
    /// any is missing or short.
    pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
        let registers = Registers::new(&BLOCKS, blocks);
        let word = |address| registers.word(address);
        let grid_w = registers.signed(169)?;
        let battery = battery(&registers, [190, 184, 183, 191])?;
        // Bought: 79 between its words is the grid's frequency.
        let at = [(96, 97), (78, 80), (81, 82), (72, 73), (74, 75), (85, 86)];
        let counters = counters(&registers, at)?;
        Some(Reading {
            solar_w: u32::from(word(186)?) + u32::from(word(187)?),
            grid_w,
            load_w: i32::from(word(178)?),
            battery_w: battery.w,
            battery_soc: battery.soc,
            battery_mv: Some(battery.mv),
            battery_ma: Some(battery.ma),
            grid_phase_dv: vec![u32::from(word(150)?)],
            grid_phase_w: vec![grid_w],
            temperature_dc: Some(temperature(&registers, 90)?),
            counters: Some(counters),
        })
    }
}

#[cfg(test)]
mod tests;
