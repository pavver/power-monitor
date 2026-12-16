//! Anenji hybrid inverters over Modbus RTU on their RS232 port (9600 8N1,
//! unit 1). The 6.2 kW and the 11 kW keep different maps: two features.
//! They count no energy but their panels', so a `Meter` counts it. The
//! maps are the vendor's SMG-II protocol (6.2 kW) and the SMG II 8/11 kW
//! one as working configs read them; neither is checked on our units yet.

use crate::inverter::Reading;
use crate::modbus::Registers;

/// The battery's flow from its voltage and its current (plus is charge,
/// as both maps give it), in the reading's terms: plus is out.
fn battery(registers: &Registers, volts: u16, amperes: u16) -> Option<(i32, i32)> {
    let dv = i32::from(registers.word(volts)?);
    let da = registers.signed(amperes)?;
    Some((-(dv * da) / 100, -da * 100))
}

fn soc(registers: &Registers, address: u16) -> Option<Option<u8>> {
    let soc = registers.word(address)?;
    Some(u8::try_from(soc).ok().filter(|soc| *soc <= 100))
}

/// The 6.2 kW (ANJ-6200W): one block, as the vendor's document and a
/// working bridge read it.
pub mod six {
    use super::*;

    pub const BLOCKS: [(u16, u16); 1] = [(200, 35)];

    pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
        let registers = Registers::new(&BLOCKS, blocks);
        let (battery_w, battery_ma) = battery(&registers, 215, 232)?;
        Some(Reading {
            solar_w: registers.signed(223)?.max(0).unsigned_abs(),
            // Mains power: what the house takes from the grid.
            grid_w: registers.signed(204)?,
            load_w: registers.signed(213)?,
            battery_w,
            battery_soc: soc(&registers, 229)?,
            battery_mv: Some(u32::from(registers.word(215)?) * 100),
            battery_ma: Some(battery_ma),
            grid_phase_dv: vec![u32::from(registers.word(202)?)],
            grid_phase_w: vec![registers.signed(204)?],
            temperature_dc: Some(registers.signed(227)? * 10),
            counters: None,
        })
    }
}

/// The 11 kW (ANJ-HHS-11000W): small blocks, as the one config known to
/// work on it reads them, never across reserved registers.
pub mod eleven {
    use super::*;

    pub const BLOCKS: [(u16, u16); 7] = [
        (201, 4),
        (231, 1),
        (277, 4),
        (338, 3),
        (348, 1),
        (353, 1),
        (391, 1),
    ];

    pub fn reading(blocks: &[Vec<u16>]) -> Option<Reading> {
        let registers = Registers::new(&BLOCKS, blocks);
        let (battery_w, battery_ma) = battery(&registers, 277, 278)?;
        // L1's grid power: plus taken from the grid, minus fed to it.
        let grid_w = registers.signed(340)?;
        Some(Reading {
            solar_w: u32::from(registers.word(353)?) + u32::from(registers.word(391)?),
            grid_w,
            load_w: i32::from(registers.word(348)?),
            battery_w,
            battery_soc: soc(&registers, 280)?,
            battery_mv: Some(u32::from(registers.word(277)?) * 100),
            battery_ma: Some(battery_ma),
            grid_phase_dv: vec![u32::from(registers.word(338)?)],
            grid_phase_w: vec![grid_w],
            temperature_dc: Some(registers.signed(231)? * 10),
            counters: None,
        })
    }
}

#[cfg(test)]
mod tests;
