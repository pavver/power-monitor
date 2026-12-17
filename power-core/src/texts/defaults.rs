//! Default templates, automations, and status configuration.

use autotext::automation::{Action, Automation, Trigger};
use autotext::status::StatusConfig;

/// Default templates provided out of the box.
pub const DEFAULT_TEMPLATES: [(&str, &str); 7] = [
    (
        "svitlo",
        "{mains1=on?{!mains2=off?Мережа увімкнена ✅}{mains2=off?Мережа 2 вимкнена ❗}}{mains1=off?Мережа вимкнена ❌}{!mains1?⚠️ Датчик мережі недоступний}{mains1_was?\n{mains1=on?⏱ Мережі не було {mains1_was}}{mains1=off?⏱ Мережа була {mains1_was}}}",
    ),
    (
        "battery_icon",
        "{!battery_soc?{battery_voltage?🔋}{!battery_voltage?❔}}{battery_soc>=80?🔋}{battery_soc<80?{battery_soc>=50?🔋½}{battery_soc<50?{battery_soc>=20?🪫}{battery_soc<20?🪫‼️}}}",
    ),
    (
        "battery",
        "{@battery_icon} {battery_soc?{battery_soc}% ({bms_energy?{bms_energy} кВт·год}{!bms_energy?{battery_voltage} В})}{!battery_soc?{battery_voltage?{battery_voltage} В}{!battery_voltage?⚠️ Дані батареї недоступні}}",
    ),
    (
        "runtime",
        "{bms_runtime?\n⏳ Вистачить на ~{bms_runtime}}{bms_charge_time?\n⏳ До повного ~{bms_charge_time}}",
    ),
    (
        "load",
        "{bms_current>0?📈 Заряджається: {bms_current} А ({bms_power} Вт)}{bms_current<0?📉 Розряджається: {bms_current} А ({bms_power} Вт)}{@runtime}",
    ),
    (
        "update_time",
        "{time?🕒 Оновлено о {time}}",
    ),
    (
        crate::texts::library::STATUS_TEMPLATE,
        "{device}: {@svitlo}\n\n{@battery}{bms_current?\n{@load}}{time?\n\n{@update_time}}",
    ),
];

/// Returns the standard default templates.
pub fn default_templates() -> [(&'static str, &'static str); 7] {
    DEFAULT_TEMPLATES
}

/// Returns the standard automations installed by default.
pub fn default_automations() -> Vec<Automation> {
    vec![
        Automation {
            trigger: Trigger::Change {
                sensor: "ip".to_string(),
            },
            conditions: Vec::new(),
            action: Action::Send,
            text: "🌐 {device}: нова адреса панелі http://{ip}/".to_string(),
        },
        // The day report: the day before's energy appears with the
        // inverter's first reading after midnight.
        Automation {
            trigger: Trigger::Change {
                sensor: "yesterday_date".to_string(),
            },
            conditions: Vec::new(),
            action: Action::Send,
            text: DAY_REPORT.to_string(),
        },
    ]
}

const DAY_REPORT: &str = "📊 {device}: енергія за {yesterday_date}, кВт·год\n\
    ☀️ Сонце: {yesterday_solar}\n\
    🔌 Мережа: куплено {yesterday_bought}, продано {yesterday_sold}\n\
    🔋 Акумулятор: заряджено {yesterday_charged}, віддано {yesterday_discharged}\n\
    🏠 Будинок: {yesterday_load}";

/// Returns the default status message configuration.
pub fn default_status_config() -> StatusConfig {
    StatusConfig {
        every_ms: 300_000,
        important: vec!["mains1".to_string(), "mains2".to_string()],
        keep_at_bottom: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery;
    use crate::clock;
    use crate::power::PowerState;
    use crate::texts::values::{self, values, Snapshot};
    use autotext::template::render_with;

    #[test]
    fn default_templates_pass_validation_and_check_calls() {
        let lib = DEFAULT_TEMPLATES;
        let has_tmpl = |name: &str| lib.iter().any(|(n, _)| *n == name);

        for (name, text) in DEFAULT_TEMPLATES {
            autotext::template::validate(
                text,
                &|v| {
                    if values::known(v) {
                        None
                    } else {
                        Some(autotext::template::TemplateError::Unknown)
                    }
                },
                &has_tmpl,
            )
            .unwrap_or_else(|e| panic!("template '{name}' failed validation: {e}"));

            autotext::library::check_calls(name, text, &lib)
                .unwrap_or_else(|e| panic!("template '{name}' failed check_calls: {e}"));
        }
    }

    #[test]
    fn default_automation_passes_validation() {
        let autos = default_automations();
        assert_eq!(autos.len(), 2);
        let lib = DEFAULT_TEMPLATES;
        let has_tmpl = |name: &str| lib.iter().any(|(n, _)| *n == name);

        for auto in &autos {
            autotext::automation::validate(auto, &values::known)
                .unwrap_or_else(|e| panic!("default automation failed validation: {e}"));

            autotext::template::validate(
                &auto.text,
                &|v| {
                    if values::known(v) {
                        None
                    } else {
                        Some(autotext::template::TemplateError::Unknown)
                    }
                },
                &has_tmpl,
            )
            .unwrap_or_else(|e| panic!("default automation text failed template validation: {e}"));

            autotext::library::check_calls("", &auto.text, &lib)
                .unwrap_or_else(|e| panic!("default automation text failed check_calls: {e}"));
        }
    }

    /// Sent as the day before's energy appears: right after midnight.
    #[test]
    fn the_day_report_tells_the_day_before_s_energy() {
        let report = &default_automations()[1];
        assert_eq!(
            report.trigger,
            Trigger::Change {
                sensor: "yesterday_date".into()
            }
        );
        let snap = Snapshot {
            yesterday: Some(crate::days::Finished {
                date: crate::clock::Local::new(2026, 12, 16, 0, 0),
                energy: crate::inverter::Counters {
                    solar_wh: 18_440,
                    bought_wh: 3_210,
                    sold_wh: 1_020,
                    charged_wh: 6_050,
                    discharged_wh: 5_349,
                    load_wh: 15_901,
                },
            }),
            ..divider_snapshot(PowerState::Present, None)
        };
        let v = values(&snap);
        let mut out = String::new();
        render_with(&report.text, &v.as_slice(), &DEFAULT_TEMPLATES, &mut out).unwrap();
        assert_eq!(
            out,
            "📊 Дім: енергія за 16.12.2026, кВт·год\n\
             ☀️ Сонце: 18.4\n\
             🔌 Мережа: куплено 3.2, продано 1.0\n\
             🔋 Акумулятор: заряджено 6.1, віддано 5.3\n\
             🏠 Будинок: 15.9"
        );
    }

    fn render_status(snap: &Snapshot) -> String {
        let v = values(snap);
        let slice = v.as_slice();
        let lib = DEFAULT_TEMPLATES;
        let mut out = String::new();
        let status_tmpl = lib.iter().find(|(k, _)| *k == "status").unwrap().1;
        render_with(status_tmpl, &slice, &lib, &mut out).unwrap();
        out
    }

    #[test]
    fn render_default_status_case1_bms_charging() {
        let bms = battery::Reading {
            voltage_mv: 53_200,
            soc: 92,
            remaining_mah: 120_000,
            capacity_mah: 200_000,
            current_ma: 12_500,
            power_mw: 665_000,
        };
        let snap = Snapshot {
            device: "Дім",
            mains: Some(PowerState::Present),
            mains2: None,
            mains1_was_ms: None,
            ip: Some("192.168.1.50"),
            voltage_mv: Some(53_200),
            bms: Some(&bms),
            pack: None,
            local: Some(clock::Local::new(2026, 11, 20, 14, 30)),
            inverter: None,
            yesterday: None,
        };

        let rendered = render_status(&snap);
        let expected = "Дім: Мережа увімкнена ✅\n\n\
                        🔋 92% (6.38 кВт·год)\n\
                        📈 Заряджається: 12.5 А (665 Вт)\n⏳ До повного ~6 год 24 хв\n\n\
                        🕒 Оновлено о 14:30";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_default_status_case2_bms_discharging() {
        let bms = battery::Reading {
            voltage_mv: 50_800,
            soc: 45,
            remaining_mah: 60_000,
            capacity_mah: 200_000,
            current_ma: -6_200,
            power_mw: -315_000,
        };
        let snap = Snapshot {
            device: "Дім",
            mains: Some(PowerState::Absent),
            mains2: None,
            mains1_was_ms: None,
            ip: Some("192.168.1.50"),
            voltage_mv: Some(50_800),
            bms: Some(&bms),
            pack: None,
            local: Some(clock::Local::new(2026, 11, 20, 18, 0)),
            inverter: None,
            yesterday: None,
        };

        let rendered = render_status(&snap);
        let expected = "Дім: Мережа вимкнена ❌\n\n\
                        🪫 45% (3.05 кВт·год)\n\
                        📉 Розряджається: -6.2 А (-315 Вт)\n⏳ Вистачить на ~9 год 40 хв\n\n\
                        🕒 Оновлено о 18:00";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_default_status_case3_divider_only() {
        let snap = Snapshot {
            device: "Дім",
            mains: Some(PowerState::Present),
            mains2: None,
            mains1_was_ms: None,
            ip: Some("192.168.1.50"),
            voltage_mv: Some(12_450),
            bms: None,
            pack: None,
            local: Some(clock::Local::new(2026, 11, 20, 10, 15)),
            inverter: None,
            yesterday: None,
        };

        let rendered = render_status(&snap);
        let expected = "Дім: Мережа увімкнена ✅\n\n\
                        🔋 12.45 В\n\n\
                        🕒 Оновлено о 10:15";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_default_status_case4_nothing_measured_and_clock_unset() {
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

        let rendered = render_status(&snap);
        let expected = "Дім: ⚠️ Датчик мережі недоступний\n\n\
                        ❔ ⚠️ Дані батареї недоступні";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_default_status_case5_divider_and_pack_without_bms() {
        let lead = crate::pack::Pack::new(crate::pack::Chemistry::Lead, 6).ok();
        let at = |mv| {
            render_status(&Snapshot {
                voltage_mv: Some(mv),
                pack: lead,
                ..divider_snapshot(PowerState::Absent, None)
            })
        };
        assert_eq!(at(12_450), "Дім: Мережа вимкнена ❌\n\n🔋 84% (12.45 В)");
        assert_eq!(at(12_100), "Дім: Мережа вимкнена ❌\n\n🔋½ 53% (12.10 В)");
        assert_eq!(at(11_700), "Дім: Мережа вимкнена ❌\n\n🪫 27% (11.70 В)");
        assert_eq!(at(11_000), "Дім: Мережа вимкнена ❌\n\n🪫‼️ 6% (11.00 В)");
    }

    fn divider_snapshot<'a>(mains: PowerState, mains2: Option<PowerState>) -> Snapshot<'a> {
        Snapshot {
            device: "Дім",
            mains: Some(mains),
            mains2,
            mains1_was_ms: None,
            ip: None,
            voltage_mv: Some(12_450),
            bms: None,
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        }
    }

    fn uzo(state: PowerState) -> Option<PowerState> {
        Some(state)
    }

    #[test]
    fn status_tells_the_second_input_tripped_while_mains_is_on() {
        let rendered = render_status(&divider_snapshot(
            PowerState::Present,
            uzo(PowerState::Absent),
        ));
        assert_eq!(rendered, "Дім: Мережа 2 вимкнена ❗\n\n🔋 12.45 В");
    }

    #[test]
    fn mains_is_on_only_with_the_second_input_on_too() {
        let rendered = render_status(&divider_snapshot(
            PowerState::Present,
            uzo(PowerState::Present),
        ));
        assert_eq!(rendered, "Дім: Мережа увімкнена ✅\n\n🔋 12.45 В");
    }

    #[test]
    fn an_outage_is_an_outage_whatever_the_second_input_says() {
        // Without mains the second input has no voltage either: that is the outage itself.
        let rendered = render_status(&divider_snapshot(
            PowerState::Absent,
            uzo(PowerState::Absent),
        ));
        assert_eq!(rendered, "Дім: Мережа вимкнена ❌\n\n🔋 12.45 В");
    }

    #[test]
    fn mains_is_on_while_the_second_input_is_not_built_in_or_not_yet_known() {
        let rendered = render_status(&divider_snapshot(PowerState::Present, None));
        assert_eq!(rendered, "Дім: Мережа увімкнена ✅\n\n🔋 12.45 В");
    }

    #[test]
    fn a_change_of_either_input_is_important() {
        assert_eq!(
            default_status_config().important,
            vec!["mains1".to_string(), "mains2".to_string()]
        );
    }

    fn discharging_snapshot<'a>(
        bms: &'a battery::Reading,
        mains: PowerState,
        mains2: Option<PowerState>,
    ) -> Snapshot<'a> {
        Snapshot {
            device: "Дім",
            mains: Some(mains),
            mains2,
            mains1_was_ms: None,
            ip: None,
            voltage_mv: None,
            bms: Some(bms),
            pack: None,
            local: None,
            inverter: None,
            yesterday: None,
        }
    }

    const DISCHARGING: battery::Reading = battery::Reading {
        voltage_mv: 50_800,
        soc: 45,
        remaining_mah: 60_000,
        capacity_mah: 200_000,
        current_ma: -6_000,
        power_mw: -305_000,
    };

    #[test]
    fn runtime_shows_while_the_breaker_is_tripped() {
        let rendered = render_status(&discharging_snapshot(
            &DISCHARGING,
            PowerState::Present,
            uzo(PowerState::Absent),
        ));
        assert!(
            rendered.ends_with("📉 Розряджається: -6.0 А (-305 Вт)\n⏳ Вистачить на ~10 год"),
            "{rendered}"
        );
    }

    #[test]
    fn runtime_follows_the_current_not_the_mains() {
        // An inverter may draw from the battery with mains on: the forecast still matters.
        for mains2 in [None, uzo(PowerState::Present)] {
            let rendered = render_status(&discharging_snapshot(
                &DISCHARGING,
                PowerState::Present,
                mains2,
            ));
            assert!(
                rendered.ends_with("📉 Розряджається: -6.0 А (-305 Вт)\n⏳ Вистачить на ~10 год"),
                "{rendered}"
            );
        }
    }

    #[test]
    fn under_20_watts_either_way_is_idle_no_current_and_no_forecast() {
        for (current_ma, power_mw) in [(-50, -2_500), (-380, -19_999), (370, 19_999), (0, 0)] {
            let idle = battery::Reading {
                current_ma,
                power_mw,
                ..DISCHARGING
            };
            let rendered = render_status(&discharging_snapshot(&idle, PowerState::Absent, None));
            assert_eq!(
                rendered, "Дім: Мережа вимкнена ❌\n\n🪫 45% (3.05 кВт·год)",
                "{power_mw} mW"
            );
        }
    }

    #[test]
    fn from_20_watts_the_current_and_the_forecast_show() {
        let draw = battery::Reading {
            current_ma: -400,
            power_mw: -20_000,
            ..DISCHARGING
        };
        let rendered = render_status(&discharging_snapshot(&draw, PowerState::Absent, None));
        assert!(
            rendered.ends_with("📉 Розряджається: -0.4 А (-20 Вт)\n⏳ Вистачить на ~6 д 6 год"),
            "{rendered}"
        );
    }

    #[test]
    fn charge_time_shows_in_an_outage() {
        // Solar panels charge the battery while the grid is down.
        let solar = battery::Reading {
            capacity_mah: 100_000,
            current_ma: 5_000,
            power_mw: 260_000,
            ..DISCHARGING
        };
        let rendered = render_status(&discharging_snapshot(&solar, PowerState::Absent, None));
        assert!(
            rendered.ends_with("📈 Заряджається: 5.0 А (260 Вт)\n⏳ До повного ~8 год"),
            "{rendered}"
        );
    }

    #[test]
    fn status_tells_how_long_the_mains_stayed_before_the_change() {
        let status = |mains, was| {
            render_status(&Snapshot {
                mains1_was_ms: was,
                ..divider_snapshot(mains, None)
            })
        };
        let lasted = Some((3 * 60 + 10) * 60_000);
        assert_eq!(
            status(PowerState::Present, lasted),
            "Дім: Мережа увімкнена ✅\n⏱ Мережі не було 3 год 10 хв\n\n🔋 12.45 В"
        );
        assert_eq!(
            status(PowerState::Absent, lasted),
            "Дім: Мережа вимкнена ❌\n⏱ Мережа була 3 год 10 хв\n\n🔋 12.45 В"
        );
        assert_eq!(
            status(PowerState::Present, None),
            "Дім: Мережа увімкнена ✅\n\n🔋 12.45 В",
            "unknown: no word on it"
        );
    }
}
