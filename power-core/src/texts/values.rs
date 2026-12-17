//! Global template values visible to all templates and automations.

use crate::battery;
use crate::clock;
use crate::days;
use crate::inverter;
use crate::message::format_duration;
use crate::pack::Pack;
use crate::power::PowerState;

/// All measured and system values at a point in time.
#[derive(Debug, Clone, Copy)]
pub struct Snapshot<'a> {
    pub device: &'a str,
    /// Input 1, right after the meter.
    pub mains: Option<PowerState>,
    /// Input 2: `None` while unknown or not built in.
    pub mains2: Option<PowerState>,
    /// How long the mains stayed as it was before its last change: `None`
    /// until a change the device saw both ends of.
    pub mains1_was_ms: Option<u64>,
    pub ip: Option<&'a str>,
    pub voltage_mv: Option<u32>,
    pub bms: Option<&'a battery::Reading>,
    /// The pack the charge is estimated for without a BMS.
    pub pack: Option<Pack>,
    pub local: Option<clock::Local>,
    /// The inverter's last reading, in a build with one.
    pub inverter: Option<&'a inverter::Reading>,
    /// The day before's energy, when the inverter was watched all of it.
    pub yesterday: Option<days::Finished>,
}

/// Template variable names in standard display order.
pub const NAMES: [&str; 27] = [
    "device",
    "mains1",
    "mains2",
    "mains1_was",
    "ip",
    "battery_voltage",
    "battery_soc",
    "bms_voltage",
    "bms_energy",
    "bms_current",
    "bms_power",
    "bms_runtime",
    "bms_charge_time",
    "solar_power",
    "grid_power",
    "load_power",
    "inverter_battery_power",
    "grid_voltage",
    "yesterday_date",
    "yesterday_solar",
    "yesterday_bought",
    "yesterday_sold",
    "yesterday_charged",
    "yesterday_discharged",
    "yesterday_load",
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
    entries: [(&'static str, Option<String>); 27],
}

impl Values {
    /// Borrows values as a vector of pairs for autotext APIs.
    pub fn as_slice(&self) -> Vec<(&str, Option<&str>)> {
        self.entries
            .iter()
            .map(|&(k, ref v)| (k, v.as_deref()))
            .collect()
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
    let mains2_str = s.mains2.map(on_off);

    let battery_voltage_str = s.voltage_mv.map(|mv| format!("{:.2}", f64::from(mv) / 1e3));
    let time_str = s.local.map(|l| l.time());
    let date_str = s.local.map(|l| l.date());

    let (volt, energy, curr, power) = match s.bms {
        Some(bms) => {
            let [_, (_, v), (_, e), (_, c), (_, p)] = bms.values();
            // An idle battery's current and power say nothing: they are left
            // out, so the texts show no line for them.
            let flow = (!bms.is_idle()).then_some((c, p));
            let (c, p) = flow.unzip();
            (Some(v), Some(e), c, p)
        }
        None => (None, None, None, None),
    };

    let inverter = |shown: fn(&inverter::Reading) -> String| s.inverter.map(shown);
    let yesterday = |wh: fn(&inverter::Counters) -> u64| {
        // In tenths of a kilowatt-hour, rounded half up.
        let tenths = |wh: u64| (wh + 50) / 100;
        s.yesterday
            .map(|day| tenths(wh(&day.energy)))
            .map(|t| format!("{}.{}", t / 10, t % 10))
    };

    Values {
        entries: [
            ("device", Some(s.device.to_string())),
            ("mains1", mains_str),
            ("mains2", mains2_str),
            ("mains1_was", s.mains1_was_ms.map(format_duration)),
            ("ip", s.ip.map(ToString::to_string)),
            ("battery_voltage", battery_voltage_str),
            ("battery_soc", battery_soc(s).map(|soc| soc.to_string())),
            ("bms_voltage", volt),
            ("bms_energy", energy),
            ("bms_current", curr),
            ("bms_power", power),
            (
                "bms_runtime",
                s.bms
                    .and_then(battery::Reading::runtime_ms)
                    .map(format_duration),
            ),
            (
                "bms_charge_time",
                s.bms
                    .and_then(battery::Reading::charge_time_ms)
                    .map(format_duration),
            ),
            ("solar_power", inverter(|r| r.solar_w.to_string())),
            ("grid_power", inverter(|r| r.grid_w.to_string())),
            ("load_power", inverter(|r| r.load_w.to_string())),
            (
                "inverter_battery_power",
                inverter(|r| r.battery_w.to_string()),
            ),
            ("grid_voltage", inverter(grid_voltage)),
            ("yesterday_date", s.yesterday.map(|day| day.date.date())),
            ("yesterday_solar", yesterday(|c| c.solar_wh)),
            ("yesterday_bought", yesterday(|c| c.bought_wh)),
            ("yesterday_sold", yesterday(|c| c.sold_wh)),
            ("yesterday_charged", yesterday(|c| c.charged_wh)),
            ("yesterday_discharged", yesterday(|c| c.discharged_wh)),
            ("yesterday_load", yesterday(|c| c.load_wh)),
            ("time", time_str),
            ("date", date_str),
        ],
    }
}

/// The charge (%): the BMS's, else the inverter's, else estimated from the
/// voltage by the pack.
pub fn battery_soc(s: &Snapshot) -> Option<u8> {
    match (s.bms, s.inverter.and_then(|r| r.battery_soc)) {
        (Some(bms), _) => Some(bms.soc),
        (None, Some(soc)) => Some(soc),
        (None, None) => Some(s.pack?.soc(s.voltage_mv?)),
    }
}

/// Each phase's voltage, as "230.1 / 229.8 / 231.0".
fn grid_voltage(reading: &inverter::Reading) -> String {
    let phases: Vec<String> = reading
        .grid_phase_dv
        .iter()
        .map(|dv| format!("{}.{}", dv / 10, dv % 10))
        .collect();
    phases.join(" / ")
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
        let reading = battery::Reading {
            voltage_mv: 52_400,
            soc: 85,
            remaining_mah: 100_000,
            capacity_mah: 200_000,
            current_ma: 15_000,
            power_mw: 786_000,
        };
        let local = clock::Local::new(2026, 11, 20, 14, 30);
        let snap = Snapshot {
            device: "Головний",
            mains: Some(PowerState::Present),
            mains2: Some(PowerState::Absent),
            mains1_was_ms: None,
            ip: Some("192.168.1.55"),
            voltage_mv: Some(52_400),
            bms: Some(&reading),
            pack: None,
            local: Some(local),
            inverter: None,
            yesterday: None,
        };

        let v = values(&snap);
        assert_eq!(v.get("device"), Some("Головний"));
        assert_eq!(v.get("mains1"), Some("on"));
        assert_eq!(v.get("mains2"), Some("off"));
        assert_eq!(v.get("ip"), Some("192.168.1.55"));
        assert_eq!(v.get("battery_voltage"), Some("52.40"));
        assert_eq!(v.get("battery_soc"), Some("85"));
        assert_eq!(v.get("bms_voltage"), Some("52.40"));
        assert_eq!(v.get("bms_energy"), Some("5.24"));
        assert_eq!(v.get("bms_current"), Some("15.0"));
        assert_eq!(v.get("bms_power"), Some("786"));
        assert_eq!(v.get("bms_runtime"), None, "charging: no runtime");
        assert_eq!(
            v.get("bms_charge_time"),
            Some("6 год 40 хв"),
            "100 Ah missing at 15 A"
        );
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
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        };

        let v = values(&snap);
        assert_eq!(v.get("device"), Some("Дім"));
        assert_eq!(v.get("mains1"), None);
        assert_eq!(v.get("mains2"), None);
        assert_eq!(v.get("ip"), None);
        assert_eq!(v.get("battery_voltage"), None);
        assert_eq!(v.get("battery_soc"), None);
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
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        };
        assert_eq!(values(&snap_on).get("mains1"), Some("on"));

        let snap_off = Snapshot {
            device: "Д",
            mains: Some(PowerState::Absent),
            mains2: None,
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms: None,
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        };
        assert_eq!(values(&snap_off).get("mains1"), Some("off"));
    }

    #[test]
    fn the_charge_comes_from_the_bms_else_from_the_voltage_by_the_pack() {
        let lfp = Pack::new(crate::pack::Chemistry::LiFePo4, 16).ok();
        let reading = battery::Reading {
            voltage_mv: 52_160,
            soc: 47,
            remaining_mah: 0,
            capacity_mah: 0,
            current_ma: 0,
            power_mw: 0,
        };
        let snap = |voltage_mv, bms, pack| Snapshot {
            device: "Д",
            mains: None,
            mains2: None,
            mains1_was_ms: None,
            ip: None,
            voltage_mv,
            bms,
            pack,
            local: None,
            inverter: None,
            yesterday: None,
        };
        let soc = |s: Snapshot| values(&s).get("battery_soc").map(str::to_string);
        assert_eq!(soc(snap(Some(52_160), None, lfp)), Some("50".into()));
        assert_eq!(
            soc(snap(Some(52_160), Some(&reading), lfp)),
            Some("47".into()),
            "the BMS knows better"
        );
        assert_eq!(soc(snap(None, Some(&reading), None)), Some("47".into()));
        assert_eq!(soc(snap(Some(52_160), None, None)), None, "no pack set");
        assert_eq!(soc(snap(None, None, lfp)), None, "no voltage");
    }

    #[test]
    fn runtime_while_the_bms_reports_a_discharge() {
        let reading = battery::Reading {
            voltage_mv: 50_800,
            soc: 45,
            remaining_mah: 60_000,
            capacity_mah: 200_000,
            current_ma: -6_000,
            power_mw: -305_000,
        };
        let snap = Snapshot {
            device: "Д",
            mains: Some(PowerState::Absent),
            mains2: None,
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms: Some(&reading),
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        };
        assert_eq!(values(&snap).get("bms_runtime"), Some("10 год"));
    }

    #[test]
    fn how_long_the_mains_stayed_before_its_last_change() {
        let snap = |mains1_was_ms| Snapshot {
            device: "Д",
            mains: Some(PowerState::Present),
            mains2: None,
            mains1_was_ms,
            ip: None,
            voltage_mv: None,
            bms: None,
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        };
        let was = |ms| values(&snap(ms)).get("mains1_was").map(str::to_string);
        assert_eq!(
            was(Some((2 * 60 + 15) * 60_000)),
            Some("2 год 15 хв".into())
        );
        assert_eq!(was(None), None, "no change seen from start to end");
    }

    fn inverter_reading() -> crate::inverter::Reading {
        crate::inverter::Reading {
            solar_w: 4_210,
            grid_w: -1_350,
            load_w: 1_900,
            battery_w: -960,
            battery_soc: Some(77),
            battery_mv: Some(53_100),
            battery_ma: Some(-18_100),
            grid_phase_dv: vec![2_301, 2_298, 2_310],
            grid_phase_w: vec![-450, -450, -450],
            temperature_dc: Some(412),
            counters: None,
        }
    }

    fn with_inverter<'a>(
        inverter: Option<&'a crate::inverter::Reading>,
        bms: Option<&'a battery::Reading>,
    ) -> Snapshot<'a> {
        Snapshot {
            device: "Д",
            mains: Some(PowerState::Present),
            mains2: None,
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms,
            pack: None,
            local: None,
            inverter,
            yesterday: None,
        }
    }

    /// Sun on the roof: selling to the grid and charging the battery.
    #[test]
    fn the_inverter_s_flows_as_it_reads_them() {
        let reading = inverter_reading();
        let v = values(&with_inverter(Some(&reading), None));
        assert_eq!(v.get("solar_power"), Some("4210"));
        assert_eq!(v.get("grid_power"), Some("-1350"));
        assert_eq!(v.get("load_power"), Some("1900"));
        assert_eq!(v.get("inverter_battery_power"), Some("-960"));
        assert_eq!(v.get("grid_voltage"), Some("230.1 / 229.8 / 231.0"));
        assert_eq!(v.get("battery_soc"), Some("77"), "the inverter's, no BMS");
    }

    #[test]
    fn without_an_inverter_its_values_are_unknown() {
        let v = values(&with_inverter(None, None));
        for name in [
            "solar_power",
            "grid_power",
            "load_power",
            "inverter_battery_power",
            "grid_voltage",
            "battery_soc",
        ] {
            assert_eq!(v.get(name), None, "{name}");
        }
    }

    #[test]
    fn a_bms_knows_the_charge_better_than_the_inverter() {
        let reading = inverter_reading();
        let bms = battery::Reading {
            voltage_mv: 53_000,
            soc: 81,
            remaining_mah: 0,
            capacity_mah: 0,
            current_ma: 0,
            power_mw: 0,
        };
        let v = values(&with_inverter(Some(&reading), Some(&bms)));
        assert_eq!(v.get("battery_soc"), Some("81"));
        let without_soc = crate::inverter::Reading {
            battery_soc: None,
            ..reading
        };
        let lfp = crate::pack::Pack::new(crate::pack::Chemistry::LiFePo4, 16).ok();
        let snap = Snapshot {
            voltage_mv: Some(52_160),
            pack: lfp,
            ..with_inverter(Some(&without_soc), None)
        };
        assert_eq!(values(&snap).get("battery_soc"), Some("50"), "the estimate");
    }

    #[test]
    fn the_day_before_s_energy_in_kilowatt_hours() {
        let yesterday = days::Finished {
            date: clock::Local::new(2026, 12, 16, 0, 0),
            energy: crate::inverter::Counters {
                solar_wh: 18_440,
                bought_wh: 3_210,
                sold_wh: 0,
                charged_wh: 6_050,
                discharged_wh: 5_349,
                load_wh: 15_901,
            },
        };
        let snap = Snapshot {
            yesterday: Some(yesterday),
            ..with_inverter(None, None)
        };
        let v = values(&snap);
        assert_eq!(v.get("yesterday_date"), Some("16.12.2026"));
        assert_eq!(v.get("yesterday_solar"), Some("18.4"));
        assert_eq!(v.get("yesterday_bought"), Some("3.2"));
        assert_eq!(v.get("yesterday_sold"), Some("0.0"));
        assert_eq!(v.get("yesterday_charged"), Some("6.1"));
        assert_eq!(v.get("yesterday_discharged"), Some("5.3"));
        assert_eq!(v.get("yesterday_load"), Some("15.9"));
        let v = values(&with_inverter(None, None));
        assert_eq!(v.get("yesterday_date"), None);
        assert_eq!(v.get("yesterday_solar"), None);
    }
}
