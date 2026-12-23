//! A battery as a BMS reports it, whichever BMS that is: the reading every
//! driver gives, and what the messages and the page make of it.

use serde::Serialize;

/// What a BMS reports, in its own units: what the page and the messages show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reading {
    pub voltage_mv: u32,
    pub soc: u8,
    pub remaining_mah: u32,
    /// What the battery holds when full.
    pub capacity_mah: u32,
    pub current_ma: i32,
    pub power_mw: i32,
}

/// What a BMS says it is, for the page: model and versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub model: String,
    pub hardware: String,
    pub software: String,
}

/// Template variables for a reading, in the order the page lists them.
pub const VARIABLES: [&str; 5] = [
    "battery_soc",
    "bms_voltage",
    "bms_energy",
    "bms_current",
    "bms_power",
];

/// Below this power, either way, the battery idles: its current is the
/// BMS's own and noise, too small for a forecast or for a line of its own.
const IDLE_MW: u32 = 20_000;

impl Reading {
    /// A reading from a BMS that gives the charge in percent of the full
    /// capacity: what is left and the power follow from them. `None` when
    /// they do not fit the reading's units.
    pub fn from_percent(
        voltage_mv: u32,
        current_ma: i32,
        soc: u8,
        capacity_mah: u32,
    ) -> Option<Self> {
        let power_mw = i64::from(voltage_mv) * i64::from(current_ma) / 1000;
        Some(Self {
            voltage_mv,
            soc,
            remaining_mah: u32::try_from(u64::from(capacity_mah) * u64::from(soc) / 100).ok()?,
            capacity_mah,
            current_ma,
            power_mw: i32::try_from(power_mw).ok()?,
        })
    }

    /// How long what is left lasts at the current draw; `None` unless the
    /// battery is discharging.
    pub fn runtime_ms(&self) -> Option<u64> {
        (!self.is_idle() && self.current_ma < 0).then(|| self.ms_at_current(self.remaining_mah))
    }

    /// How long until full at the current charge; `None` unless the battery
    /// is charging and not full yet.
    pub fn charge_time_ms(&self) -> Option<u64> {
        let missing_mah = self.capacity_mah.saturating_sub(self.remaining_mah);
        (!self.is_idle() && self.current_ma > 0 && missing_mah > 0)
            .then(|| self.ms_at_current(missing_mah))
    }

    /// Under 20 W either way: neither charging nor discharging to speak of.
    pub fn is_idle(&self) -> bool {
        self.power_mw.unsigned_abs() < IDLE_MW
    }

    /// Milliseconds `mah` takes at the present current, either way.
    fn ms_at_current(&self, mah: u32) -> u64 {
        u64::from(mah) * 3_600_000 / u64::from(self.current_ma.unsigned_abs())
    }

    /// Each of `VARIABLES` with its value as people read it, without units:
    /// percent, volts, the energy left in kilowatt-hours, amperes, and watts.
    pub fn values(&self) -> [(&'static str, String); 5] {
        let volts = f64::from(self.voltage_mv) / 1e3;
        let kwh = f64::from(self.remaining_mah) * f64::from(self.voltage_mv) / 1e9;
        let amperes = f64::from(self.current_ma) / 1e3;
        let watts = (f64::from(self.power_mw) / 1e3).round() as i32;
        let current_str = match format!("{amperes:.1}") {
            s if s == "-0.0" => "0.0".to_string(),
            s => s,
        };
        let [soc, voltage, energy, current, power] = VARIABLES;
        [
            (soc, self.soc.to_string()),
            (voltage, format!("{volts:.2}")),
            (energy, format!("{kwh:.2}")),
            (current, current_str),
            (power, watts.to_string()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_negative_and_zero_current() {
        let r = Reading {
            voltage_mv: 50_000,
            soc: 50,
            remaining_mah: 20_000,
            capacity_mah: 200_000,
            current_ma: -12_300,
            power_mw: -615_000,
        };
        assert_eq!(r.values()[3], ("bms_current", "-12.3".into()));
        assert_eq!(r.values()[4], ("bms_power", "-615".into()));

        let r0 = Reading {
            voltage_mv: 50_000,
            soc: 50,
            remaining_mah: 20_000,
            capacity_mah: 200_000,
            current_ma: 0,
            power_mw: 0,
        };
        assert_eq!(r0.values()[3], ("bms_current", "0.0".into()));
        assert_eq!(r0.values()[4], ("bms_power", "0".into()));

        let tiny = Reading {
            current_ma: -30,
            ..r0
        };
        assert_eq!(tiny.values()[3], ("bms_current", "0.0".into()), "no -0.0");
    }

    fn discharging(remaining_mah: u32, current_ma: i32) -> Reading {
        Reading {
            voltage_mv: 52_000,
            soc: 50,
            remaining_mah,
            capacity_mah: 200_000,
            current_ma,
            power_mw: current_ma * 52,
        }
    }

    #[test]
    fn charge_time_is_what_is_missing_over_the_current_put_in() {
        assert_eq!(
            discharging(100_000, 20_000).charge_time_ms(),
            Some(5 * 3_600_000)
        );
    }

    #[test]
    fn charge_time_is_unknown_unless_really_charging_a_battery_not_full() {
        // At 52 V, 384 mA is 19.97 W: idle.
        for current_ma in [-15_000, 0, 384] {
            assert_eq!(
                discharging(100_000, current_ma).charge_time_ms(),
                None,
                "{current_ma}"
            );
        }
        assert_eq!(discharging(200_000, 5_000).charge_time_ms(), None, "full");
        assert!(discharging(100_000, 385).charge_time_ms().is_some());
    }

    #[test]
    fn runtime_is_what_is_left_over_the_current_drawn() {
        assert_eq!(
            discharging(100_000, -20_000).runtime_ms(),
            Some(5 * 3_600_000)
        );
        assert_eq!(
            discharging(60_000, -6_200).runtime_ms(),
            Some(60_000 * 3_600_000 / 6_200)
        );
    }

    #[test]
    fn runtime_is_unknown_unless_really_discharging() {
        // Charging, or idle: under 20 W (384 mA at 52 V is 19.97 W).
        for current_ma in [15_000, 0, -384] {
            assert_eq!(
                discharging(100_000, current_ma).runtime_ms(),
                None,
                "{current_ma}"
            );
        }
        assert!(discharging(100_000, -385).runtime_ms().is_some());
    }

    #[test]
    fn power_without_current_has_no_runtime_nor_charge_time() {
        let r = Reading {
            power_mw: 25_000,
            ..discharging(100_000, 0)
        };
        assert_eq!((r.runtime_ms(), r.charge_time_ms()), (None, None));
    }
}
