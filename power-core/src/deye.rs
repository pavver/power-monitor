//! Deye 3-phase hybrid inverters (SUN-…-SG0xLP3/HP3) over Modbus RTU: the
//! registers read and the reading they make (Deye's "Modbus address list"
//! for 3-phase models; one map for all of them). Holding registers, unit 1
//! unless set otherwise on the inverter.

use crate::inverter::{Counters, Reading};

/// The holding registers read, as `(start, count)`: the energy counters
/// and temperature, the battery and the grid, the load and the panels.
pub const BLOCKS: [(u16, u16); 3] = [(500, 42), (586, 40), (650, 34)];

/// The reading from the answers to `BLOCKS`, in their order; `None` if
/// any is missing or short.
pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
    let registers = Registers(blocks);
    let word = |address| registers.word(address);
    let signed = |address| word(address).map(|w| i32::from(w as i16));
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
            solar_wh: registers.energy(534)?,
            bought_wh: registers.energy(522)?,
            sold_wh: registers.energy(524)?,
            charged_wh: registers.energy(516)?,
            discharged_wh: registers.energy(518)?,
            load_wh: registers.energy(527)?,
        }),
    })
}

/// The answers to `BLOCKS`, by register address.
struct Registers<'a>(&'a [Vec<u16>]);

impl Registers<'_> {
    fn word(&self, address: u16) -> Option<u16> {
        BLOCKS
            .iter()
            .zip(self.0)
            .find(|((start, count), _)| (*start..start + count).contains(&address))
            .and_then(|((start, _), words)| words.get(usize::from(address - start)))
            .copied()
    }

    /// A 32-bit counter of tenths of a kilowatt-hour, low word first, in
    /// watt-hours.
    fn energy(&self, low: u16) -> Option<u64> {
        let tenths = u64::from(self.word(low)?) | u64::from(self.word(low + 1)?) << 16;
        Some(tenths * 100)
    }
}

#[cfg(test)]
mod tests;
