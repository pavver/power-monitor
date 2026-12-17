//! The inverters' register maps: the one of this build's feature (`MAP`),
//! or with `inverter-auto` each model's (`of`); the reading asked block by
//! block over the serial line.

use std::time::Duration;

use power_core::inverter::Reading;
use power_core::inverter_probe::{Model, UNIT};

use crate::serial::Line;

/// What a feature reads.
pub struct Map {
    pub model: Model,
    blocks: &'static [(u16, u16)],
    /// Between requests, as the makers' own loggers leave.
    gap: Duration,
    reading: fn(&[Vec<u16>]) -> Option<Reading>,
}

#[cfg(any(feature = "inverter-deye-3p", feature = "inverter-auto"))]
const DEYE_3P: Map = Map {
    model: Model::Deye3p,
    blocks: &power_core::deye::three::BLOCKS,
    gap: Duration::from_millis(100),
    reading: power_core::deye::three::reading,
};

#[cfg(any(feature = "inverter-deye-1p", feature = "inverter-auto"))]
const DEYE_1P: Map = Map {
    model: Model::Deye1p,
    blocks: &power_core::deye::one::BLOCKS,
    gap: Duration::from_millis(100),
    reading: power_core::deye::one::reading,
};

#[cfg(any(feature = "inverter-anenji-6k", feature = "inverter-auto"))]
const ANENJI_6K: Map = Map {
    model: Model::Anenji6k,
    blocks: &power_core::anenji::six::BLOCKS,
    gap: Duration::from_millis(200),
    reading: power_core::anenji::six::reading,
};

#[cfg(any(feature = "inverter-anenji-11k", feature = "inverter-auto"))]
const ANENJI_11K: Map = Map {
    model: Model::Anenji11k,
    blocks: &power_core::anenji::eleven::BLOCKS,
    gap: Duration::from_millis(200),
    reading: power_core::anenji::eleven::reading,
};

#[cfg(feature = "inverter-deye-3p")]
pub const MAP: &Map = &DEYE_3P;
#[cfg(feature = "inverter-deye-1p")]
pub const MAP: &Map = &DEYE_1P;
#[cfg(feature = "inverter-anenji-6k")]
pub const MAP: &Map = &ANENJI_6K;
#[cfg(feature = "inverter-anenji-11k")]
pub const MAP: &Map = &ANENJI_11K;

/// Each model's map, for the automatic build.
#[cfg(feature = "inverter-auto")]
pub fn of(model: Model) -> &'static Map {
    match model {
        Model::Deye3p => &DEYE_3P,
        Model::Deye1p => &DEYE_1P,
        Model::Anenji6k => &ANENJI_6K,
        Model::Anenji11k => &ANENJI_11K,
    }
}

impl Map {
    pub fn read(&self, line: &mut Line) -> Result<Reading, String> {
        let mut answers = Vec::with_capacity(self.blocks.len());
        for &(start, count) in self.blocks {
            answers.push(line.holding(UNIT, start, count)?);
            std::thread::sleep(self.gap);
        }
        (self.reading)(&answers).ok_or_else(|| "інвертор дав неповні дані".into())
    }
}
