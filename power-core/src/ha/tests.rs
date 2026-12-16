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
        .into_iter()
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
    assert_eq!(discovery(&DEVICE, &NOTHING).len(), ENTITIES.len());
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
    let all = discovery(&device, &fitted);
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
        .iter()
        .find(|(topic, _)| topic.contains("/battery_voltage/"))
        .unwrap();
    let voltage: Value = serde_json::from_str(voltage).unwrap();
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
