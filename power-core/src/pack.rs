//! The battery pack without a BMS: its chemistry and how many cells are in
//! series. The charge is estimated from the pack voltage (the divider) by
//! the chemistry's table of resting cell voltages. Under load or on charge
//! the voltage is off its resting value, so the estimate is rough.

use serde::Serialize;

use crate::form;

/// What the cells are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Chemistry {
    LiFePo4,
    LiIon,
    Lead,
}

impl Chemistry {
    pub const ALL: [Self; 3] = [Self::LiFePo4, Self::LiIon, Self::Lead];

    /// The name in forms and in storage.
    pub fn id(self) -> &'static str {
        match self {
            Self::LiFePo4 => "lifepo4",
            Self::LiIon => "liion",
            Self::Lead => "lead",
        }
    }

    fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|chemistry| chemistry.id() == id)
    }

    /// Resting cell voltage (mV) for each charge (%), from empty to full.
    pub fn table(self) -> &'static [(u16, u8)] {
        match self {
            Self::LiFePo4 => &[
                (2500, 0),
                (3000, 10),
                (3200, 20),
                (3220, 30),
                (3250, 40),
                (3260, 50),
                (3270, 60),
                (3300, 70),
                (3320, 80),
                (3350, 90),
                (3400, 100),
            ],
            Self::LiIon => &[
                (3000, 0),
                (3450, 10),
                (3550, 20),
                (3620, 30),
                (3680, 40),
                (3740, 50),
                (3800, 60),
                (3870, 70),
                (3950, 80),
                (4060, 90),
                (4180, 100),
            ],
            // Per 2 V cell: a 12 V block is 6 of them.
            Self::Lead => &[
                (1750, 0),
                (1885, 10),
                (1930, 20),
                (1958, 30),
                (1983, 40),
                (2010, 50),
                (2033, 60),
                (2053, 70),
                (2070, 80),
                (2083, 90),
                (2117, 100),
            ],
        }
    }
}

/// Cells in series and their chemistry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pack {
    chemistry: Chemistry,
    cells: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackError {
    Chemistry,
    Cells,
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Chemistry => "Тип акумулятора: lifepo4, liion або lead.",
            Self::Cells => "Кількість комірок — ціле число від 1 до 32.",
        })
    }
}

impl Pack {
    pub const MAX_CELLS: u8 = 32;

    pub fn new(chemistry: Chemistry, cells: u8) -> Result<Self, PackError> {
        match cells {
            1..=Self::MAX_CELLS => Ok(Self { chemistry, cells }),
            _ => Err(PackError::Cells),
        }
    }

    pub fn chemistry(&self) -> Chemistry {
        self.chemistry
    }

    pub fn cells(&self) -> u8 {
        self.cells
    }

    /// Reads `chemistry` and `cells`; an empty `chemistry`: no pack set.
    pub fn from_form(body: &str) -> Result<Option<Self>, PackError> {
        let fields = form::parse(body);
        let chemistry = form::field(&fields, "chemistry").trim();
        if chemistry.is_empty() {
            return Ok(None);
        }
        let chemistry = Chemistry::of(chemistry).ok_or(PackError::Chemistry)?;
        let cells = form::field(&fields, "cells")
            .trim()
            .parse()
            .map_err(|_| PackError::Cells)?;
        Self::new(chemistry, cells).map(Some)
    }

    /// How it is kept; `None` is kept as "" (no pack).
    pub fn to_stored(pack: Option<Self>) -> String {
        pack.map_or_else(String::new, |pack| {
            form::encode(&[
                ("chemistry", pack.chemistry.id()),
                ("cells", &pack.cells.to_string()),
            ])
        })
    }

    /// The pack to use given what was kept (`None`: never chosen, so the
    /// build's); a pack taken away on the page is kept as "", and stays away.
    pub fn from_stored(stored: Option<&str>, built_in: Option<Self>) -> Option<Self> {
        match stored {
            None => built_in,
            Some(stored) => Self::from_form(stored).ok().flatten(),
        }
    }

    /// The pack a build brings, from `PACK_CHEMISTRY` and `PACK_CELLS`: both,
    /// or neither for none.
    pub fn built_in(chemistry: Option<&str>, cells: Option<&str>) -> Result<Option<Self>, String> {
        match (chemistry, cells) {
            (None, None) => Ok(None),
            (Some(chemistry), Some(cells)) => {
                Self::from_form(&form::encode(&[("chemistry", chemistry), ("cells", cells)]))
                    .map_err(|error| match error {
                        PackError::Chemistry => format!("PACK_CHEMISTRY: {error}"),
                        PackError::Cells => format!("PACK_CELLS: {error}"),
                    })
            }
            _ => Err("задайте обидва: PACK_CHEMISTRY і PACK_CELLS".to_string()),
        }
    }

    /// The variables that build this pack.
    pub fn env(&self) -> [(&'static str, String); 2] {
        [
            ("PACK_CHEMISTRY", self.chemistry.id().to_string()),
            ("PACK_CELLS", self.cells.to_string()),
        ]
    }

    /// The estimated charge (%) at `pack_mv`: the table between its rows,
    /// held at 0 and 100 outside it.
    pub fn soc(&self, pack_mv: u32) -> u8 {
        let table = self.table();
        let at = table.partition_point(|&(mv, _)| mv <= pack_mv);
        match (at.checked_sub(1).map(|i| table[i]), table.get(at)) {
            (None, _) => 0,
            (Some((_, soc)), None) => soc,
            (Some((low_mv, low)), Some(&(high_mv, high))) => {
                let (span, into, rise) =
                    (high_mv - low_mv, pack_mv - low_mv, u32::from(high - low));
                low + u8::try_from((into * rise + span / 2) / span).unwrap_or(high - low)
            }
        }
    }

    /// The table for the whole pack: (pack mV, %), from empty to full.
    pub fn table(&self) -> Vec<(u32, u8)> {
        self.chemistry
            .table()
            .iter()
            .map(|&(mv, soc)| (u32::from(mv) * u32::from(self.cells), soc))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(chemistry: Chemistry, cells: u8) -> Pack {
        Pack::new(chemistry, cells).unwrap()
    }

    #[test]
    fn a_lifepo4_16s_reads_its_charge_from_the_pack_voltage() {
        let lfp = pack(Chemistry::LiFePo4, 16);
        assert_eq!(lfp.soc(54_400), 100);
        assert_eq!(lfp.soc(58_000), 100, "charging: held at full");
        assert_eq!(lfp.soc(52_160), 50);
        assert_eq!(lfp.soc(51_200), 20);
        assert_eq!(lfp.soc(44_000), 5, "halfway between 2.5 V and 3.0 V a cell");
        assert_eq!(lfp.soc(40_000), 0);
        assert_eq!(lfp.soc(10_000), 0, "below the table: empty");
    }

    #[test]
    fn each_chemistry_has_its_own_curve() {
        assert_eq!(pack(Chemistry::Lead, 6).soc(12_700), 100);
        assert_eq!(pack(Chemistry::Lead, 6).soc(12_060), 50);
        assert_eq!(pack(Chemistry::Lead, 12).soc(24_120), 50, "a 24 V bank");
        assert_eq!(pack(Chemistry::LiIon, 13).soc(48_620), 50);
        assert_eq!(pack(Chemistry::LiIon, 1).soc(3_710), 45, "between rows");
    }

    #[test]
    fn every_table_rises_from_empty_to_full() {
        for chemistry in Chemistry::ALL {
            let table = chemistry.table();
            assert_eq!(
                (table[0].1, table[table.len() - 1].1),
                (0, 100),
                "{chemistry:?}"
            );
            assert!(
                table.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1),
                "{chemistry:?}"
            );
        }
    }

    #[test]
    fn the_pack_table_is_the_cell_table_times_the_cells() {
        let table = pack(Chemistry::LiFePo4, 16).table();
        assert_eq!(
            (table[0], table[table.len() - 1]),
            ((40_000, 0), (54_400, 100))
        );
    }

    #[test]
    fn a_pack_is_read_from_the_page_and_kept() {
        let lfp = pack(Chemistry::LiFePo4, 16);
        assert_eq!(
            Pack::from_form("chemistry=lifepo4&cells=+16+"),
            Ok(Some(lfp))
        );
        assert_eq!(Pack::from_form("chemistry=&cells=16"), Ok(None));
        assert_eq!(Pack::from_form(""), Ok(None));
        assert_eq!(
            Pack::from_form("chemistry=nicd&cells=4"),
            Err(PackError::Chemistry)
        );
        for cells in ["0", "33", "", "x"] {
            assert_eq!(
                Pack::from_form(&format!("chemistry=lead&cells={cells}")),
                Err(PackError::Cells),
                "{cells}"
            );
        }
        assert_eq!(
            Pack::from_form("chemistry=lead&cells=32").map(|p| p.map(|p| p.cells())),
            Ok(Some(32))
        );
        let lead = pack(Chemistry::Lead, 6);
        assert_eq!(
            Pack::from_stored(Some(&Pack::to_stored(Some(lfp))), Some(lead)),
            Some(lfp)
        );
        assert_eq!(
            Pack::from_stored(Some(&Pack::to_stored(None)), Some(lead)),
            None,
            "the owner took the pack away: the build's stays away"
        );
        assert_eq!(
            Pack::from_stored(None, Some(lead)),
            Some(lead),
            "never chosen"
        );
        assert_eq!(Pack::from_stored(None, None), None);
    }

    #[test]
    fn a_build_brings_both_or_neither() {
        assert_eq!(Pack::built_in(None, None), Ok(None));
        assert_eq!(
            Pack::built_in(Some("lifepo4"), Some("16")),
            Ok(Some(pack(Chemistry::LiFePo4, 16)))
        );
        for (chemistry, cells) in [(Some("lifepo4"), None), (None, Some("16"))] {
            assert_eq!(
                Pack::built_in(chemistry, cells),
                Err("задайте обидва: PACK_CHEMISTRY і PACK_CELLS".to_string())
            );
        }
        let wrong = Pack::built_in(Some("nicd"), Some("4")).unwrap_err();
        assert!(
            wrong.starts_with("PACK_CHEMISTRY") && wrong.contains("lifepo4"),
            "{wrong}"
        );
        let wrong = Pack::built_in(Some("lead"), Some("40")).unwrap_err();
        assert!(
            wrong.starts_with("PACK_CELLS") && wrong.contains("від 1 до 32"),
            "{wrong}"
        );
        assert_eq!(
            pack(Chemistry::LiFePo4, 16).env(),
            [
                ("PACK_CHEMISTRY", "lifepo4".to_string()),
                ("PACK_CELLS", "16".to_string())
            ]
        );
    }

    #[test]
    fn a_refusal_tells_the_owner_what_fits() {
        assert!(PackError::Cells.to_string().contains("від 1 до 32"));
        assert!(PackError::Chemistry.to_string().contains("lifepo4"));
    }
}
