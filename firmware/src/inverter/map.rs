//! A Deye 3-phase hybrid on RS485: each block of power_core::deye in turn,
//! made into one reading.

use std::time::Duration;

use power_core::inverter::Reading;
use power_core::{deye, modbus};

use crate::rs485::Bus;

pub const MODEL: &str = "Deye (3 фази)";
/// The inverter's Modbus address as it comes from the factory.
const UNIT: u8 = 1;
/// A block of 40 registers takes about 0.1 s at 9600 baud; the inverter
/// answers within half a second.
const ANSWER: Duration = Duration::from_secs(1);
/// Between requests, as Deye's own loggers leave.
const GAP: Duration = Duration::from_millis(100);

pub fn read(bus: &mut Bus) -> Result<Reading, String> {
    let mut blocks = Vec::with_capacity(deye::BLOCKS.len());
    for (start, count) in deye::BLOCKS {
        let request = modbus::read_holding(UNIT, start, count);
        let words = bus.exchange(&request, ANSWER, |reply| {
            modbus::registers(UNIT, count, reply).map_err(|e| e.to_string())
        })?;
        blocks.push(words);
        std::thread::sleep(GAP);
    }
    deye::reading(&blocks).ok_or_else(|| "інвертор дав неповні дані".into())
}
