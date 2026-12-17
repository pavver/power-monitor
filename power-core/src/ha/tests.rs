use serde_json::{json, Value};

use super::*;

const DEVICE: Device = Device {
    id: "a1b2c3d4e5f6",
    name: "Дім",
    version: "v1",
    url: None,
};
const NOTHING: Fitted = Fitted {
    mains2: false,
    divider: false,
    charge: false,
    inverter_phases: 0,
};

fn snap(mains: Option<PowerState>, mains2: Option<PowerState>) -> Snapshot<'static> {
    Snapshot {
        device: "Дім",
        mains,
        mains2,
        mains1_was_ms: None,
        ip: None,
        voltage_mv: None,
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

fn parsed(state: &State) -> Value {
    serde_json::from_str(&state.json).unwrap()
}

fn announced(fitted: &Fitted) -> Vec<String> {
    discovery(&DEVICE, fitted)
        .filter(|(_, payload)| !payload.is_empty())
        .map(|(topic, _)| topic)
        .collect()
}

#[test]
fn state_carries_both_inputs_and_the_voltage_and_null_for_the_unknown() {
    let snap = Snapshot {
        voltage_mv: Some(52_400),
        ..snap(Some(PowerState::Present), uzo(PowerState::Absent))
    };
    assert_eq!(
        parsed(&state(&snap)),
        json!({"mains1": "on", "mains2": "off", "battery_voltage": 52.4, "battery_soc": null})
    );
    assert_eq!(
        parsed(&state(&self::snap(None, None))),
        json!({"mains1": null, "mains2": null, "battery_voltage": null, "battery_soc": null})
    );
}

#[test]
fn state_carries_the_charge_estimated_by_the_pack() {
    let pack = crate::pack::Pack::new(crate::pack::Chemistry::LiFePo4, 16).ok();
    let snap = Snapshot {
        voltage_mv: Some(52_160),
        pack,
        ..snap(Some(PowerState::Present), None)
    };
    assert_eq!(parsed(&state(&snap))["battery_soc"], json!(50));
}

#[test]
fn only_what_is_fitted_is_announced() {
    assert_eq!(
        announced(&NOTHING),
        ["homeassistant/binary_sensor/a1b2c3d4e5f6/mains1/config"]
    );
    let everything = Fitted {
        mains2: true,
        divider: true,
        charge: true,
        inverter_phases: 0,
    };
    assert_eq!(
        announced(&everything),
        [
            "homeassistant/binary_sensor/a1b2c3d4e5f6/mains1/config",
            "homeassistant/binary_sensor/a1b2c3d4e5f6/mains2/config",
            "homeassistant/sensor/a1b2c3d4e5f6/battery_voltage/config",
            "homeassistant/sensor/a1b2c3d4e5f6/battery_soc/config",
        ]
    );
}

#[test]
fn an_entity_no_longer_fitted_is_taken_away_with_an_empty_announcement() {
    // Every topic is always sent, so switching a part off clears it in Home Assistant.
    assert_eq!(discovery(&DEVICE, &NOTHING).count(), ENTITIES.len());
}

#[test]
fn an_announcement_ties_the_entity_to_the_device_and_its_state() {
    let device = Device {
        url: Some("http://192.168.1.5/".into()),
        ..DEVICE
    };
    let fitted = Fitted {
        mains2: true,
        ..NOTHING
    };
    let all: Vec<_> = discovery(&device, &fitted).collect();
    let payload = |key: &str| -> Value {
        let (_, payload) = all
            .iter()
            .find(|(topic, _)| topic.contains(&format!("/{key}/")))
            .unwrap();
        serde_json::from_str(payload).unwrap()
    };
    assert_eq!(
        payload("mains2"),
        json!({
            "name": "Мережа 2", "uniq_id": "a1b2c3d4e5f6_mains2",
            "stat_t": "power_monitor/a1b2c3d4e5f6/state", "val_tpl": "{{ value_json.mains2 }}",
            "avty_t": "power_monitor/a1b2c3d4e5f6/status", "dev_cla": "power", "pl_on": "on", "pl_off": "off",
            "dev": {"ids": ["power_monitor_a1b2c3d4e5f6"], "name": "Дім", "mdl": "Монітор світла", "sw": "v1", "cu": "http://192.168.1.5/"},
        })
    );
    let voltage = discovery(
        &device,
        &Fitted {
            divider: true,
            ..NOTHING
        },
    );
    let (_, voltage) = voltage
        .into_iter()
        .find(|(topic, _)| topic.contains("/battery_voltage/"))
        .unwrap();
    let voltage: Value = serde_json::from_str(&voltage).unwrap();
    assert_eq!(
        (&voltage["unit_of_meas"], &voltage["stat_cla"]),
        (&json!("V"), &json!("measurement"))
    );
}

#[test]
fn an_announcement_fits_the_clients_buffer() {
    // ESP-IDF's MQTT client sends from a 1 KB buffer.
    let device = Device {
        name: &"Д".repeat(32),
        url: Some("http://192.168.100.200/".into()),
        ..DEVICE
    };
    let fitted = Fitted {
        mains2: true,
        divider: true,
        charge: true,
        inverter_phases: 0,
    };
    for (topic, payload) in discovery(&device, &fitted) {
        assert!(
            topic.len() + payload.len() < 1024 - 16,
            "{topic}: {}",
            payload.len()
        );
    }
}

#[test]
fn the_first_state_goes_out_and_the_same_again_does_not() {
    let mut pacer = Pacer::default();
    let on = state(&snap(Some(PowerState::Present), None));
    assert!(pacer.due(&on, 0));
    assert!(!pacer.due(&on, 60_000));
}

#[test]
fn a_mains_change_goes_out_at_once() {
    let mut pacer = Pacer::default();
    pacer.due(
        &state(&snap(Some(PowerState::Present), uzo(PowerState::Present))),
        0,
    );
    assert!(pacer.due(
        &state(&snap(Some(PowerState::Present), uzo(PowerState::Absent))),
        100
    ));
    assert!(pacer.due(
        &state(&snap(Some(PowerState::Absent), uzo(PowerState::Absent))),
        200
    ));
}

#[test]
fn other_changes_wait_for_the_gap() {
    let mut pacer = Pacer::default();
    let at = |mv| {
        state(&Snapshot {
            voltage_mv: Some(mv),
            ..snap(Some(PowerState::Present), None)
        })
    };
    pacer.due(&at(52_000), 0);
    assert!(!pacer.due(&at(52_100), MIN_GAP_MS - 1));
    assert!(pacer.due(&at(52_100), MIN_GAP_MS));
}

#[test]
fn after_forgetting_the_same_state_goes_out_again() {
    let mut pacer = Pacer::default();
    let on = state(&snap(Some(PowerState::Present), None));
    pacer.due(&on, 0);
    pacer.forget();
    assert!(pacer.due(&on, 1));
}

#[test]
fn topics_are_the_devices_own() {
    assert_eq!(state_topic("ab"), "power_monitor/ab/state");
    assert_eq!(availability_topic("ab"), "power_monitor/ab/status");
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
        counters: Some(crate::inverter::Counters {
            solar_wh: 12_345_678,
            bought_wh: 2_000_001,
            sold_wh: 3_500,
            charged_wh: 999,
            discharged_wh: 1_000,
            load_wh: 7_777_777,
        }),
    }
}

const INVERTER: [&str; 12] = [
    "inverter_solar_power",
    "inverter_grid_power",
    "inverter_load_power",
    "inverter_battery_power",
    "inverter_battery_voltage",
    "inverter_temperature",
    "inverter_solar_energy",
    "inverter_bought_energy",
    "inverter_sold_energy",
    "inverter_charged_energy",
    "inverter_discharged_energy",
    "inverter_load_energy",
];

fn sensor(key: &str) -> String {
    format!("homeassistant/sensor/a1b2c3d4e5f6/{key}/config")
}

#[test]
fn an_inverter_announces_its_flows_counters_and_each_phase_s_voltage() {
    let three = Fitted {
        inverter_phases: 3,
        ..NOTHING
    };
    let mut wanted = vec!["homeassistant/binary_sensor/a1b2c3d4e5f6/mains1/config".to_string()];
    wanted.extend(INVERTER.iter().map(|key| sensor(key)));
    wanted.extend((1..=3).map(|phase| sensor(&format!("inverter_grid_voltage_{phase}"))));
    let mut got = announced(&three);
    got.sort();
    wanted.sort();
    assert_eq!(got, wanted);

    let one = Fitted {
        inverter_phases: 1,
        ..NOTHING
    };
    let got = announced(&one);
    assert!(got.contains(&sensor("inverter_grid_voltage_1")));
    assert!(!got.contains(&sensor("inverter_grid_voltage_2")));
    assert_eq!(got.len(), 1 + INVERTER.len() + 1);
}

#[test]
fn the_inverter_s_entities_read_its_own_topic_and_its_counters_only_grow() {
    let fitted = Fitted {
        inverter_phases: 1,
        ..NOTHING
    };
    let all: Vec<_> = discovery(&DEVICE, &fitted).collect();
    let payload = |key: &str| -> Value {
        let (_, payload) = all.iter().find(|(topic, _)| *topic == sensor(key)).unwrap();
        serde_json::from_str(payload).unwrap()
    };
    let solar = payload("inverter_solar_power");
    assert_eq!(solar["stat_t"], "power_monitor/a1b2c3d4e5f6/inverter");
    assert_eq!(solar["unit_of_meas"], "W");
    assert_eq!(solar["dev_cla"], "power");
    assert_eq!(solar["stat_cla"], "measurement");
    let bought = payload("inverter_bought_energy");
    assert_eq!(bought["stat_t"], "power_monitor/a1b2c3d4e5f6/inverter");
    assert_eq!(bought["unit_of_meas"], "kWh");
    assert_eq!(bought["dev_cla"], "energy");
    assert_eq!(bought["stat_cla"], "total_increasing");
    assert_eq!(bought["val_tpl"], "{{ value_json.inverter_bought_energy }}");
    let mains = payload_of(&all, "mains1");
    assert_eq!(mains["stat_t"], "power_monitor/a1b2c3d4e5f6/state");
}

fn payload_of(all: &[(String, String)], key: &str) -> Value {
    let (_, payload) = all
        .iter()
        .find(|(topic, _)| topic.contains(&format!("/{key}/")))
        .unwrap();
    serde_json::from_str(payload).unwrap()
}

#[test]
fn the_inverter_s_state_in_watts_volts_degrees_and_kilowatt_hours() {
    let reading = inverter_reading();
    assert_eq!(
        inverter_topic("a1b2c3d4e5f6"),
        "power_monitor/a1b2c3d4e5f6/inverter"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&inverter_state(Some(&reading)).json).unwrap(),
        json!({
            "inverter_solar_power": 4210,
            "inverter_grid_power": -1350,
            "inverter_load_power": 1900,
            "inverter_battery_power": -960,
            "inverter_battery_voltage": 53.1,
            "inverter_temperature": 41.2,
            "inverter_grid_voltage_1": 230.1,
            "inverter_grid_voltage_2": 229.8,
            "inverter_grid_voltage_3": 231.0,
            "inverter_solar_energy": 12345.678,
            "inverter_bought_energy": 2000.001,
            "inverter_sold_energy": 3.5,
            "inverter_charged_energy": 0.999,
            "inverter_discharged_energy": 1.0,
            "inverter_load_energy": 7777.777,
        })
    );
}

/// The inverter went quiet: Home Assistant shows its values as unknown.
#[test]
fn no_reading_makes_every_inverter_value_unknown() {
    let state: Value = serde_json::from_str(&inverter_state(None).json).unwrap();
    let values = state.as_object().unwrap();
    assert_eq!(values.len(), INVERTER.len() + 3);
    assert!(values.values().all(Value::is_null));
}
