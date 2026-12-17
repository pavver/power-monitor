//! The inverter's register map, the one of this build's feature, and the
//! reading asked block by block over the serial line.

use std::time::Duration;

use power_core::inverter::Reading;
use power_core::modbus;

use crate::serial::Line;

/// The inverter's Modbus address as it comes from the factory.
const UNIT: u8 = 1;
/// A block of 40 registers takes about 0.1 s at 9600 baud; inverters
/// answer within half a second.
const ANSWER: Duration = Duration::from_secs(1);

/// What a feature reads.
pub struct Map {
    pub model: &'static str,
    #[cfg(feature = "mqtt")]
    pub phases: u8,
    blocks: &'static [(u16, u16)],
    /// Between requests, as the makers' own loggers leave.
    gap: Duration,
    reading: fn(&[Vec<u16>]) -> Option<Reading>,
}

#[cfg(feature = "inverter-deye-3p")]
pub const MAP: Map = Map {
    model: "Deye (3 фази)",
    #[cfg(feature = "mqtt")]
    phases: 3,
    blocks: &power_core::deye::three::BLOCKS,
    gap: Duration::from_millis(100),
    reading: power_core::deye::three::reading,
};

#[cfg(feature = "inverter-deye-1p")]
pub const MAP: Map = Map {
    model: "Deye (1 фаза)",
    #[cfg(feature = "mqtt")]
    phases: 1,
    blocks: &power_core::deye::one::BLOCKS,
    gap: Duration::from_millis(100),
    reading: power_core::deye::one::reading,
};

#[cfg(feature = "inverter-anenji-6k")]
pub const MAP: Map = Map {
    model: "Anenji 6,2 кВт",
    #[cfg(feature = "mqtt")]
    phases: 1,
    blocks: &power_core::anenji::six::BLOCKS,
    gap: Duration::from_millis(200),
    reading: power_core::anenji::six::reading,
};

#[cfg(feature = "inverter-anenji-11k")]
pub const MAP: Map = Map {
    model: "Anenji 11 кВт",
    #[cfg(feature = "mqtt")]
    phases: 1,
    blocks: &power_core::anenji::eleven::BLOCKS,
    gap: Duration::from_millis(200),
    reading: power_core::anenji::eleven::reading,
};

impl Map {
    pub fn read(&self, line: &mut Line) -> Result<Reading, String> {
        let mut answers = Vec::with_capacity(self.blocks.len());
        for &(start, count) in self.blocks {
            let request = modbus::read_holding(UNIT, start, count);
            let words = line.exchange(&request, ANSWER, |reply| {
                modbus::registers(UNIT, count, reply).map_err(|e| e.to_string())
            })?;
            answers.push(words);
            std::thread::sleep(self.gap);
        }
        (self.reading)(&answers).ok_or_else(|| "інвертор дав неповні дані".into())
    }
}
