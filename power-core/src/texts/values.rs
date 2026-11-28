//! Global template values visible to all templates and automations.

use crate::clock;
use crate::jk;
use crate::message::format_duration;
use crate::power::PowerState;

/// All measured and system values at a point in time.
#[derive(Debug, Clone, Copy)]
pub struct Snapshot<'a> {
    pub device: &'a str,
    pub mains: Option<PowerState>,
    /// `None` while the second input is switched off.
    pub mains2: Option<Mains2Reading<'a>>,
    pub ip: Option<&'a str>,
    pub voltage_mv: Option<u32>,
    pub bms: Option<&'a jk::Reading>,
    pub local: Option<clock::Local>,
}

/// The second mains input, switched on: its name, and its state once confirmed.
#[derive(Debug, Clone, Copy)]
pub struct Mains2Reading<'a> {
    pub name: &'a str,
    pub state: Option<PowerState>,
}

/// Template variable names in standard display order.
pub const NAMES: [&str; 15] = [
    "device",
    "mains",
    "mains2",
    "mains2_name",
    "ip",
    "battery_voltage",
    "bms_soc",
    "bms_voltage",
    "bms_energy",
    "bms_current",
    "bms_power",
    "bms_runtime",
    "bms_charge_time",
    "time",
    "date",
];

/// Checks whether `name` is one of the known template variables.
pub fn known(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Owned string representations of template variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    entries: [(&'static str, Option<String>); 15],
}

impl Values {
    /// Borrows values as a vector of pairs for autotext APIs.
    pub fn as_slice(&self) -> Vec<(&str, Option<&str>)> {
        self.entries.iter().map(|&(k, ref v)| (k, v.as_deref())).collect()
    }

    /// Looks up a variable value by name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| *k == name)
            .and_then(|(_, v)| v.as_deref())
    }
}

/// Extracts template values from a measurement snapshot.
pub fn values(s: &Snapshot) -> Values {
    let mains_str = s.mains.map(on_off);
    let mains2_str = s.mains2.and_then(|m| m.state).map(on_off);

    let battery_voltage_str = s.voltage_mv.map(|mv| format!("{:.2}", f64::from(mv) / 1e3));
    let time_str = s.local.map(|l| l.time());
    let date_str = s.local.map(|l| l.date());

    let (soc, volt, energy, curr, power) = match s.bms {
        Some(bms) => {
            let [(_, s), (_, v), (_, e), (_, c), (_, p)] = bms.values();
            (Some(s), Some(v), Some(e), Some(c), Some(p))
        }
        None => (None, None, None, None, None),
    };

    Values {
        entries: [
            ("device", Some(s.device.to_string())),
            ("mains", mains_str),
            ("mains2", mains2_str),
            ("mains2_name", s.mains2.map(|m| m.name.to_string())),
            ("ip", s.ip.map(ToString::to_string)),
            ("battery_voltage", battery_voltage_str),
            ("bms_soc", soc),
            ("bms_voltage", volt),
            ("bms_energy", energy),
            ("bms_current", curr),
            ("bms_power", power),
            ("bms_runtime", s.bms.and_then(jk::Reading::runtime_ms).map(format_duration)),
            ("bms_charge_time", s.bms.and_then(jk::Reading::charge_time_ms).map(format_duration)),
            ("time", time_str),
            ("date", date_str),
        ],
    }
}

fn on_off(state: PowerState) -> String {
    match state {
        PowerState::Present => "on",
        PowerState::Absent => "off",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_matches_names_list() {
        for name in NAMES {
            assert!(known(name));
        }
        assert!(!known("unknown_sensor"));
        assert!(!known(""));
    }

    #[test]
    fn values_with_full_measurements() {
        let reading = jk::Reading {
            voltage_mv: 52_400,
            soc: 85,
            remaining_mah: 100_000, capacity_mah: 200_000,
            current_ma: 15_000,
            power_mw: 786_000,
        };
        let local = clock::Local::new(2026, 11, 20, 14, 30);
        let snap = Snapshot {
            device: "Головний",
            mains: Some(PowerState::Present),
            mains2: Some(Mains2Reading { name: "УЗО", state: Some(PowerState::Absent) }),
            ip: Some("192.168.1.55"),
            voltage_mv: Some(52_400),
            bms: Some(&reading),
            local: Some(local),
        };

        let v = values(&snap);
        assert_eq!(v.get("device"), Some("Головний"));
        assert_eq!(v.get("mains"), Some("on"));
        assert_eq!(v.get("mains2"), Some("off"));
        assert_eq!(v.get("mains2_name"), Some("УЗО"));
        assert_eq!(v.get("ip"), Some("192.168.1.55"));
        assert_eq!(v.get("battery_voltage"), Some("52.40"));
        assert_eq!(v.get("bms_soc"), Some("85"));
        assert_eq!(v.get("bms_voltage"), Some("52.40"));
        assert_eq!(v.get("bms_energy"), Some("5.24"));
        assert_eq!(v.get("bms_current"), Some("15.0"));
        assert_eq!(v.get("bms_power"), Some("786"));
        assert_eq!(v.get("bms_runtime"), None, "charging: no runtime");
        assert_eq!(v.get("bms_charge_time"), Some("6 год 40 хв"), "100 Ah missing at 15 A");
        assert_eq!(v.get("time"), Some("14:30"));
        assert_eq!(v.get("date"), Some("20.11.2026"));

        let slice = v.as_slice();
        assert_eq!(slice.len(), NAMES.len());
        for (i, name) in NAMES.iter().enumerate() {
            assert_eq!(slice[i].0, *name);
        }
    }

    #[test]
    fn values_with_no_measurements() {
        let snap = Snapshot {
            device: "Дім",
            mains: None,
            mains2: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            local: None,
        };

        let v = values(&snap);
        assert_eq!(v.get("device"), Some("Дім"));
        assert_eq!(v.get("mains"), None);
        assert_eq!(v.get("mains2"), None);
        assert_eq!(v.get("mains2_name"), None);
        assert_eq!(v.get("ip"), None);
        assert_eq!(v.get("battery_voltage"), None);
        assert_eq!(v.get("bms_soc"), None);
        assert_eq!(v.get("bms_voltage"), None);
        assert_eq!(v.get("bms_energy"), None);
        assert_eq!(v.get("bms_current"), None);
        assert_eq!(v.get("bms_power"), None);
        assert_eq!(v.get("time"), None);
        assert_eq!(v.get("date"), None);
    }

    #[test]
    fn mains_power_state_mapping() {
        let snap_on = Snapshot {
            device: "Д",
            mains: Some(PowerState::Present),
            mains2: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            local: None,
        };
        assert_eq!(values(&snap_on).get("mains"), Some("on"));

        let snap_off = Snapshot {
            device: "Д",
            mains: Some(PowerState::Absent),
            mains2: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            local: None,
        };
        assert_eq!(values(&snap_off).get("mains"), Some("off"));
    }

    #[test]
    fn enabled_mains2_has_its_name_before_its_state_is_known() {
        let snap = Snapshot {
            device: "Д",
            mains: Some(PowerState::Present),
            mains2: Some(Mains2Reading { name: "Автомат", state: None }),
            ip: None,
            voltage_mv: None,
            bms: None,
            local: None,
        };
        let v = values(&snap);
        assert_eq!(v.get("mains2_name"), Some("Автомат"));
        assert_eq!(v.get("mains2"), None);
        let snap = Snapshot { mains2: Some(Mains2Reading { name: "Автомат", state: Some(PowerState::Present) }), ..snap };
        assert_eq!(values(&snap).get("mains2"), Some("on"));
    }

    #[test]
    fn runtime_while_the_bms_reports_a_discharge() {
        let reading = jk::Reading { voltage_mv: 50_800, soc: 45, remaining_mah: 60_000, capacity_mah: 200_000, current_ma: -6_000, power_mw: -305_000 };
        let snap = Snapshot {
            device: "Д",
            mains: Some(PowerState::Absent),
            mains2: None,
            ip: None,
            voltage_mv: None,
            bms: Some(&reading),
            local: None,
        };
        assert_eq!(values(&snap).get("bms_runtime"), Some("10 год"));
    }
}
