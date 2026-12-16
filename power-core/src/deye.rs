//! Deye 3-phase hybrid inverters (SUN-…-SG0xLP3/HP3) over Modbus RTU: the
//! registers read and the reading they make (Deye's "Modbus address list"
//! for 3-phase models; one map for all of them). Holding registers, unit 1
//! unless set otherwise on the inverter.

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
    // 32-bit counters of tenths of a kilowatt-hour, low word first.
    let energy = |low: u16| Some(u64::from(registers.low_first(low)?) * 100);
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
        temperature_dc: Some(i32::from(word(541)?) - 1_000),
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

#[cfg(test)]
mod tests;
