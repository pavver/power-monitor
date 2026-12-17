//! Deye hybrid inverters over Modbus RTU: the registers read and the
//! reading they make. Holding registers, unit 1 unless set otherwise on
//! the inverter. The 3-phase and the single-phase models keep different
//! maps: two features.

use crate::modbus::Registers;

/// 32-bit counters of tenths of a kilowatt-hour, low word at `low` and
/// high at `high`, in Wh.
fn energy(registers: &Registers, low: u16, high: u16) -> Option<u64> {
    let tenths = u32::from(registers.word(low)?) | u32::from(registers.word(high)?) << 16;
    Some(u64::from(tenths) * 100)
}

/// Temperatures are kept as tenths of a degree plus 1000.
fn temperature(registers: &Registers, address: u16) -> Option<i32> {
    Some(i32::from(registers.word(address)?) - 1_000)
}

/// 3-phase models (SUN-…-SG0xLP3/HP3): Deye's "Modbus address list" for
/// them, one map for all.
pub mod three {
    use super::{energy, temperature};
    use crate::inverter::{Counters, Reading};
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
        let energy = |low: u16| energy(&registers, low, low + 1);
        let phases = |first: u16| first..first + 3;
        Some(Reading {
            solar_w: (672..=675)
                .map(|a| word(a).map(u32::from))
                .sum::<Option<u32>>()?,
            grid_w: signed(625)?,
            load_w: signed(653)?,
            battery_w: signed(590)?,
            battery_soc: u8::try_from(word(588)?).ok().filter(|soc| *soc <= 100),
            battery_mv: Some(u32::from(word(587)?) * 10),
            battery_ma: Some(signed(591)? * 10),
            grid_phase_dv: phases(598)
                .map(|a| word(a).map(u32::from))
                .collect::<Option<_>>()?,
            grid_phase_w: phases(622).map(signed).collect::<Option<_>>()?,
            temperature_dc: Some(temperature(&registers, 541)?),
            counters: Some(Counters {
                solar_wh: energy(534)?,
                bought_wh: energy(522)?,
                sold_wh: energy(524)?,
                charged_wh: energy(516)?,
                discharged_wh: energy(518)?,
                load_wh: energy(527)?,
            }),
        })
    }
}

/// Single-phase hybrid models (SUN-…-SG0xLP1): the map the solarman
/// integration's deye_hybrid definition reads, not yet checked on one.
pub mod one {
    use super::{energy, temperature};
    use crate::inverter::{Counters, Reading};
    use crate::modbus::Registers;

    /// The energy counters and temperatures with the panels' strings, then
    /// the grid, the load and the battery.
    pub const BLOCKS: [(u16, u16); 2] = [(59, 54), (150, 42)];

    /// The reading from the answers to `BLOCKS`, in their order; `None` if
    /// any is missing or short.
    pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
        let registers = Registers::new(&BLOCKS, blocks);
        let word = |address| registers.word(address);
        let signed = |address| registers.signed(address);
        let energy = |low: u16, high: u16| energy(&registers, low, high);
        let grid_w = signed(169)?;
        Some(Reading {
            solar_w: u32::from(word(186)?) + u32::from(word(187)?),
            grid_w,
            load_w: i32::from(word(178)?),
            battery_w: signed(190)?,
            battery_soc: u8::try_from(word(184)?).ok().filter(|soc| *soc <= 100),
            battery_mv: Some(u32::from(word(183)?) * 10),
            battery_ma: Some(signed(191)? * 10),
            grid_phase_dv: vec![u32::from(word(150)?)],
            grid_phase_w: vec![grid_w],
            temperature_dc: Some(temperature(&registers, 90)?),
            counters: Some(Counters {
                solar_wh: energy(96, 97)?,
                // 79 between them is the grid's frequency.
                bought_wh: energy(78, 80)?,
                sold_wh: energy(81, 82)?,
                charged_wh: energy(72, 73)?,
                discharged_wh: energy(74, 75)?,
                load_wh: energy(85, 86)?,
            }),
        })
    }
}

#[cfg(test)]
mod tests;
