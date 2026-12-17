//! Which inverter answers on a line: the questions asked, in order, and
//! what their answers tell. A Deye keeps its device type and serial
//! number from register 0; an Anenji its protocol number at 184. Deye is
//! asked first: it would answer 184 too, with one of its settings.

use crate::serial::{self, Chip};

/// What is asked, `(start, count)`, in this order: Deye's device type and
/// serial number, then Anenji's protocol number.
pub const ASKED: [(u16, u16); 2] = [(0, 8), (184, 1)];

/// The line's speed and the inverter's Modbus address as they come from
/// the factory, the same for every model.
pub const BAUD: u32 = 9600;
pub const UNIT: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Deye3p,
    Deye1p,
    Anenji6k,
    Anenji11k,
}

impl Model {
    pub const ALL: [Model; 4] = [
        Model::Deye3p,
        Model::Deye1p,
        Model::Anenji6k,
        Model::Anenji11k,
    ];

    /// As the page names it.
    pub const fn title(self) -> &'static str {
        match self {
            Model::Deye3p => "Deye (3 фази)",
            Model::Deye1p => "Deye (1 фаза)",
            Model::Anenji6k => "Anenji 6,2 кВт",
            Model::Anenji11k => "Anenji 11 кВт",
        }
    }

    /// The chip of the inverter line it talks through: Deye's port is
    /// RS485, Anenji's RS232.
    pub const fn chip(self) -> Chip {
        match self {
            Model::Deye3p | Model::Deye1p => serial::INVERTER_RS485,
            Model::Anenji6k | Model::Anenji11k => serial::INVERTER_RS232,
        }
    }

    /// The grid phases it reads.
    pub const fn phases(self) -> u8 {
        match self {
            Model::Deye3p => 3,
            Model::Deye1p | Model::Anenji6k | Model::Anenji11k => 1,
        }
    }

    /// The one its feature names, as NVS keeps it.
    pub fn of_feature(feature: &str) -> Option<Model> {
        Model::ALL
            .into_iter()
            .find(|model| model.feature() == feature)
    }

    /// The feature that reads it.
    pub fn feature(self) -> &'static str {
        match self {
            Model::Deye3p => "inverter-deye-3p",
            Model::Deye1p => "inverter-deye-1p",
            Model::Anenji6k => "inverter-anenji-6k",
            Model::Anenji11k => "inverter-anenji-11k",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Known {
        model: Model,
        serial: Option<String>,
    },
    /// An inverter no feature reads, as it named itself.
    Unsupported(String),
}

impl Found {
    /// What the page says of it.
    pub fn text(&self) -> String {
        match self {
            Found::Known { model, serial } => {
                let serial = serial
                    .as_ref()
                    .map(|sn| format!(", SN {sn}"))
                    .unwrap_or_default();
                format!("{}{serial} · фіча «{}»", model.title(), model.feature())
            }
            Found::Unsupported(what) => format!("{what}: прошивка такий не читає"),
        }
    }

    pub fn model(&self) -> Option<Model> {
        match self {
            Found::Known { model, .. } => Some(*model),
            Found::Unsupported(_) => None,
        }
    }
}

/// The answer to `ASKED[0]`: a Deye, by its device type's high byte.
pub fn deye(words: &[u16]) -> Option<Found> {
    let [kind, _address, _protocol, ref sn @ ..] = *words else {
        return None;
    };
    let serial = serial(sn.get(..5)?);
    let known = |model| Some(Found::Known { model, serial });
    let unsupported = |what: &str| {
        Some(Found::Unsupported(format!(
            "Deye, {what} (тип {kind:#06X})"
        )))
    };
    match kind >> 8 {
        0x05 | 0x06 => known(Model::Deye3p),
        0x03 => known(Model::Deye1p),
        0x02 => unsupported("мережевий інвертор"),
        0x04 => unsupported("мікроінвертор"),
        _ => None,
    }
}

/// The answer to `ASKED[1]`: an Anenji, by its protocol number.
pub fn anenji(words: &[u16]) -> Option<Found> {
    let model = match words.first()? {
        2 => Model::Anenji6k,
        3..=6 => Model::Anenji11k,
        _ => return None,
    };
    Some(Found::Known {
        model,
        serial: None,
    })
}

/// Ten characters, two a register with the first in the high byte; only
/// letters and digits count as a serial number.
fn serial(words: &[u16]) -> Option<String> {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
    bytes
        .iter()
        .all(u8::is_ascii_alphanumeric)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests;
