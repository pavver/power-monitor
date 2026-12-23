//! What a firmware can be built with: the features an admin picks, the
//! bases they pull in, the groups that allow one at most, and what it all
//! costs. The server, the admin page and the firmware's build script all
//! decide from here.

use std::fmt;

/// A dependency no one picks: it is in a build when a chosen feature needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Base {
    /// TLS client connections (Telegram, the support server).
    Tls,
    /// Templates, conditions and automations (autotext).
    Texts,
    /// The Bluetooth LE stack (NimBLE).
    Bluetooth,
    /// A UART, for RS485/RS232 devices to come.
    Uart,
}

impl Base {
    pub const ALL: [Base; 4] = [Base::Tls, Base::Texts, Base::Bluetooth, Base::Uart];

    /// Its Cargo feature.
    pub fn id(self) -> &'static str {
        match self {
            Base::Tls => "tls",
            Base::Texts => "texts",
            Base::Bluetooth => "bluetooth",
            Base::Uart => "uart",
        }
    }

    /// The sdkconfig fragment it adds, in the firmware's folder.
    pub fn sdkconfig(self) -> Option<&'static str> {
        match self {
            Base::Bluetooth => Some("sdkconfig.bluetooth"),
            Base::Tls | Base::Texts | Base::Uart => None,
        }
    }

    /// What it costs on top of the base image; `None` until measured.
    /// Measured with measure-features.sh (docs/features.md, "Виміри").
    pub fn cost(self) -> Option<Cost> {
        match self {
            // Telegram + remote support less both of them together: what
            // they share.
            Base::Tls => Some(Cost {
                flash_kb: 150,
                heap_kb: 9,
            }),
            // Measured with Telegram, its only user.
            Base::Texts => Some(Cost {
                flash_kb: 0,
                heap_kb: 0,
            }),
            // With the JK driver, its only user: the stack and the driver
            // part only when a second Bluetooth feature comes.
            Base::Bluetooth => Some(Cost {
                flash_kb: 271,
                heap_kb: 94,
            }),
            // Measured with Deye's driver, its only user: in that feature's.
            Base::Uart => Some(Cost {
                flash_kb: 0,
                heap_kb: 0,
            }),
        }
    }
}

/// Features of which a build has one at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Bms,
    Inverter,
}

impl Group {
    pub const ALL: [Group; 2] = [Group::Bms, Group::Inverter];

    pub fn id(self) -> &'static str {
        match self {
            Group::Bms => "bms",
            Group::Inverter => "inverter",
        }
    }

    /// Whether the full set (`Set::full`) takes the group's first member:
    /// a device built before an inverter driver existed has none wired.
    pub fn in_full(self) -> bool {
        self == Group::Bms
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::Bms => "BMS",
            Group::Inverter => "Інвертор",
        }
    }
}

/// What a part takes: flash in the image, and how far it lowers the
/// lowest free heap in its heaviest use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub flash_kb: u32,
    pub heap_kb: u32,
}

/// Something an admin can put in a device's build.
#[derive(Debug, PartialEq, Eq)]
pub struct Feature {
    /// Its Cargo feature and its name in `FEATURES`.
    pub id: &'static str,
    pub title: &'static str,
    pub group: Option<Group>,
    pub needs: &'static [Base],
    /// Build variables that mean something only with it.
    pub variables: &'static [&'static str],
    /// `None` until measured.
    pub cost: Option<Cost>,
}

/// Every feature, in the order a build lists them.
pub const CATALOG: [Feature; 17] = [
    Feature {
        id: "telegram",
        title: "Telegram-бот",
        group: None,
        needs: &[Base::Tls, Base::Texts],
        variables: &["BOT_TOKEN", "BOT_CHAT_ID", "BOT_THREAD_ID"],
        // With a bot sending to a chat.
        cost: Some(Cost {
            flash_kb: 130,
            heap_kb: 18,
        }),
    },
    Feature {
        id: "mqtt",
        title: "MQTT (Home Assistant)",
        group: None,
        needs: &[],
        variables: &[
            "MQTT_ENABLED",
            "MQTT_HOST",
            "MQTT_PORT",
            "MQTT_USER",
            "MQTT_PASSWORD",
        ],
        // Connected to a broker on the home network.
        cost: Some(Cost {
            flash_kb: 83,
            heap_kb: 18,
        }),
    },
    Feature {
        id: "remote",
        title: "Віддалена підтримка",
        group: None,
        needs: &[Base::Tls],
        variables: &["REMOTE_SERVER", "DEVICE_ID", "DEVICE_SECRET"],
        cost: Some(Cost {
            flash_kb: 49,
            heap_kb: 6,
        }),
    },
    Feature {
        id: "bms-jk",
        title: "JK BMS (Bluetooth)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &["BMS_ADDRESS", "BMS_NAME"],
        // In the Bluetooth base's.
        cost: Some(Cost {
            flash_kb: 0,
            heap_kb: 0,
        }),
    },
    // The newer ANT modules (ANT-BLE…ZMUB): Bluetooth with its own
    // protocol (power_core::ant).
    Feature {
        id: "bms-ant",
        title: "ANT BMS (Bluetooth)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &["BMS_ADDRESS", "BMS_NAME"],
        // Measured reading a 16S module: 3 KB over the Bluetooth base's
        // flash, and 49 KB of heap, within its 94.
        cost: Some(Cost {
            flash_kb: 3,
            heap_kb: 0,
        }),
    },
    // A Felicity battery over Wi-Fi (power_core::felicity): found on the
    // home network, or on the air by its own access point and given the
    // home network by a short visit there. No Bluetooth.
    Feature {
        id: "bms-felicity",
        title: "Felicity по Wi-Fi",
        group: Some(Group::Bms),
        needs: &[],
        variables: &[],
        // Reading a battery every 10 s, searching the home network for it
        // when it stopped answering, the network thread's bigger stack.
        cost: Some(Cost {
            flash_kb: 95,
            heap_kb: 16,
        }),
    },
    // An ANT BMS (2021 and later) wired to the BMS line's TTL socket at
    // 19200 baud: the frames are Bluetooth's (power_core::ant).
    Feature {
        id: "bms-ant-ttl",
        title: "ANT BMS (дріт, TTL)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no BMS on the line: the UART driver, the
        // thread's stack and ANT's frames.
        cost: Some(Cost {
            flash_kb: 48,
            heap_kb: 10,
        }),
    },
    // A JK-PB wired to the BMS line's RS485 at 115200 baud, on the
    // pack's parallel bus (power_core::jk_pb).
    Feature {
        id: "bms-jk-rs485",
        title: "JK-PB BMS (дріт, RS485)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no pack on the line (each time along
        // addresses 1–15): the UART driver, the thread's stack, JK02's frames.
        cost: Some(Cost {
            flash_kb: 51,
            heap_kb: 10,
        }),
    },
    // A Felicity battery wired to the BMS line's RS485 at 9600 baud
    // (power_core::felicity_rs485).
    Feature {
        id: "bms-felicity-rs485",
        title: "Felicity (дріт, RS485)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no pack on the line (each time along
        // addresses 1–15).
        cost: Some(Cost {
            flash_kb: 48,
            heap_kb: 10,
        }),
    },
    // Whichever wired BMS answers on the BMS line (JK-PB, Felicity,
    // ANT): found by trying each, kept in NVS, then read.
    Feature {
        id: "bms-wired-auto",
        title: "BMS дротом (визначити й читати)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Searching every round with no BMS on the line: the three
        // protocols and the search.
        cost: Some(Cost {
            flash_kb: 57,
            heap_kb: 10,
        }),
    },
    // For a board whose BMS is not known yet: it says which one is near
    // (power_core::bms) and which feature reads it, and reads nothing.
    Feature {
        id: "bms-probe",
        title: "Пошук BMS (визначити тип)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &[],
        // Beyond the Bluetooth base's, measured with JK's: the search for
        // Felicity batteries, and the heap of a search that asked an ANT.
        cost: Some(Cost {
            flash_kb: 12,
            heap_kb: 1,
        }),
    },
    // A 3-phase Deye hybrid inverter on RS485 (power_core::deye::three).
    Feature {
        id: "inverter-deye-3p",
        title: "Інвертор Deye (3 фази, RS485)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line; the UART driver
        // and the thread's stack.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // A single-phase Deye hybrid inverter on RS485 (power_core::deye::one).
    Feature {
        id: "inverter-deye-1p",
        title: "Інвертор Deye (1 фаза, RS485)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // As Deye's 3-phase, with the days and the meter kept in NVS
        // since (measured after them; the others before).
        cost: Some(Cost {
            flash_kb: 33,
            heap_kb: 10,
        }),
    },
    // Anenji's 6.2 kW (power_core::anenji::six), RS232.
    Feature {
        id: "inverter-anenji-6k",
        title: "Інвертор Anenji 6,2 кВт (RS232)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line, as Deye's.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // Anenji's 11 kW (power_core::anenji::eleven), RS232.
    Feature {
        id: "inverter-anenji-11k",
        title: "Інвертор Anenji 11 кВт (RS232)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line, as Deye's.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // Which inverter answers on the line (power_core::inverter_probe) and
    // which feature reads it; reads nothing.
    Feature {
        id: "inverter-probe",
        title: "Пошук інвертора (визначити тип)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with nothing on the line: the UART driver and
        // the thread's stack, as the reading ones.
        cost: Some(Cost {
            flash_kb: 23,
            heap_kb: 10,
        }),
    },
    // Whichever inverter answers on the inverter line: found as
    // inverter-probe finds it, kept in NVS, then read with its map.
    Feature {
        id: "inverter-auto",
        title: "Інвертор (визначити й читати)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Searching every 10 s with no inverter on the line, the four maps;
        // the line opens only for a question then.
        cost: Some(Cost {
            flash_kb: 39,
            heap_kb: 6,
        }),
    },
];

/// The image every build has: its size, and the lowest free heap it
/// leaves in its heaviest use. `None` until measured.
///
/// Measured 2026-12-16 on an ESP32 v3.1 devboard with measure-features.sh:
/// three minutes busy as an open panel, lowest free heap since start.
/// Every part is rounded up and the heap down, and parts add up to more
/// than builds take (the full image is 1676 KB and 136 KB of heap, its
/// parts 1756 KB and 145 KB), so a budget errs on the safe side.
pub const BASE_COST: Option<BaseCost> = Some(BaseCost {
    flash_kb: 1_073,
    free_heap_kb: 177,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BaseCost {
    pub flash_kb: u32,
    pub free_heap_kb: u32,
}

/// An OTA slot (partitions.csv: 0x1E0000).
pub const FLASH_SLOT_KB: u32 = 1_920;
/// Flash kept free in a slot, for the next update to grow into.
pub const FLASH_RESERVE_KB: u32 = 64;
/// Heap kept free at the heaviest moment: below it, start-up crashed.
pub const HEAP_RESERVE_KB: u32 = 24;

/// A build's features: known ones, one per group at most, in catalog order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    catalog: &'static [Feature],
    features: Vec<&'static Feature>,
}

/// Why a list of features cannot be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Unknown(String),
    SameGroup {
        group: Group,
        first: &'static str,
        second: &'static str,
    },
    /// A build variable given for a feature the build has not.
    Without {
        variable: String,
        feature: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Unknown(id) => write!(f, "невідома фіча «{id}»"),
            Error::SameGroup {
                group,
                first,
                second,
            } => write!(
                f,
                "{}: можна лише одну з «{first}» і «{second}»",
                group.title()
            ),
            Error::Without { variable, feature } => {
                write!(f, "{variable} потрібна лише з фічею «{feature}»")
            }
        }
    }
}

impl std::error::Error for Error {}

impl Set {
    /// Every feature but the alternatives of a group, and no group that
    /// needs wiring (`Group::in_full`): what every device had before builds
    /// had features.
    pub fn full() -> Self {
        Self::full_of(&CATALOG)
    }

    /// Reads a comma-separated list; blanks and repeats are let through.
    pub fn parse(list: &str) -> Result<Self, Error> {
        Self::parse_of(&CATALOG, list)
    }

    fn full_of(catalog: &'static [Feature]) -> Self {
        let mut features: Vec<&'static Feature> = Vec::new();
        for feature in catalog {
            if feature.group.is_none_or(Group::in_full) && rival(&features, feature).is_none() {
                features.push(feature);
            }
        }
        Self { catalog, features }
    }

    fn parse_of(catalog: &'static [Feature], list: &str) -> Result<Self, Error> {
        let mut chosen = Vec::new();
        for id in list.split(',').map(str::trim).filter(|id| !id.is_empty()) {
            let feature = catalog
                .iter()
                .find(|f| f.id == id)
                .ok_or_else(|| Error::Unknown(id.to_string()))?;
            if let Some((group, other)) = rival(&chosen, feature) {
                return Err(Error::SameGroup {
                    group,
                    first: other.id,
                    second: feature.id,
                });
            }
            chosen.push(feature);
        }
        let features = catalog
            .iter()
            .filter(|f| chosen.iter().any(|c| c.id == f.id))
            .collect();
        Ok(Self { catalog, features })
    }

    pub fn has(&self, id: &str) -> bool {
        self.features.iter().any(|f| f.id == id)
    }

    pub fn features(&self) -> impl Iterator<Item = &'static Feature> + '_ {
        self.features.iter().copied()
    }

    /// The list `parse` reads back.
    pub fn list(&self) -> String {
        let ids: Vec<&str> = self.features.iter().map(|f| f.id).collect();
        ids.join(",")
    }

    /// The bases the features need, each once.
    pub fn bases(&self) -> Vec<Base> {
        Base::ALL
            .into_iter()
            .filter(|base| self.features.iter().any(|f| f.needs.contains(base)))
            .collect()
    }

    /// The Cargo features to build with: the features, then their bases.
    pub fn cargo_features(&self) -> Vec<&'static str> {
        let features = self.features.iter().map(|f| f.id);
        features
            .chain(self.bases().into_iter().map(Base::id))
            .collect()
    }

    /// The sdkconfig files, the base one first.
    pub fn sdkconfig(&self) -> Vec<&'static str> {
        let fragments = self.bases().into_iter().filter_map(Base::sdkconfig);
        std::iter::once("sdkconfig.defaults")
            .chain(fragments)
            .collect()
    }

    /// Where Cargo builds it: each sdkconfig is a whole ESP-IDF build of its
    /// own, so builds that differ in it must not share a folder. A build with
    /// every fragment uses the usual `target`.
    pub fn target_dir(&self) -> String {
        let bases = self.bases();
        let missing = Base::ALL
            .into_iter()
            .filter(|base| base.sdkconfig().is_some() && !bases.contains(base));
        missing.fold("target".to_string(), |dir, base| {
            format!("{dir}-no-{}", base.id())
        })
    }

    /// Refuses a variable of a feature the build has not; others are not
    /// this module's to judge.
    pub fn allows(&self, variable: &str) -> Result<(), Error> {
        let takes = |f: &&Feature| f.variables.contains(&variable);
        if self.features.iter().any(takes) {
            return Ok(());
        }
        match self.catalog.iter().find(takes) {
            Some(feature) => Err(Error::Without {
                variable: variable.to_string(),
                feature: feature.id,
            }),
            None => Ok(()),
        }
    }

    /// What the features and their bases cost together; `None` while any
    /// part is unmeasured.
    pub fn cost(&self) -> Option<Cost> {
        let parts = self.features.iter().map(|f| f.cost);
        let bases = self.bases().into_iter().map(Base::cost);
        parts.chain(bases).try_fold(
            Cost {
                flash_kb: 0,
                heap_kb: 0,
            },
            |sum, cost| {
                let cost = cost?;
                Some(Cost {
                    flash_kb: sum.flash_kb + cost.flash_kb,
                    heap_kb: sum.heap_kb + cost.heap_kb,
                })
            },
        )
    }
}

/// How a build stands against the device's flash and heap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// The image, KB.
    pub flash_kb: u32,
    pub flash_limit_kb: u32,
    /// Heap taken at the heaviest moment, KB.
    pub heap_kb: u32,
    pub heap_limit_kb: u32,
}

impl Budget {
    /// `None` while the base or a part of `set` is unmeasured.
    pub fn of(set: &Set, base: Option<BaseCost>) -> Option<Self> {
        let base = base?;
        let cost = set.cost()?;
        Some(Self {
            flash_kb: base.flash_kb + cost.flash_kb,
            flash_limit_kb: FLASH_SLOT_KB - FLASH_RESERVE_KB,
            heap_kb: cost.heap_kb,
            heap_limit_kb: base.free_heap_kb.saturating_sub(HEAP_RESERVE_KB),
        })
    }

    pub fn fits(&self) -> bool {
        self.flash_kb <= self.flash_limit_kb && self.heap_kb <= self.heap_limit_kb
    }
}

/// Another feature of `feature`'s group among `chosen`, with the group.
fn rival(chosen: &[&'static Feature], feature: &Feature) -> Option<(Group, &'static Feature)> {
    let group = feature.group?;
    let other = chosen
        .iter()
        .find(|f| f.group == Some(group) && f.id != feature.id)?;
    Some((group, other))
}

#[cfg(test)]
mod tests;
