//! Home Assistant over MQTT: the entities the device announces (MQTT
//! discovery), the state they read, and how often it is sent.

use serde_json::{json, Map, Value};

use crate::power::PowerState;
use crate::texts::Snapshot;

/// Where Home Assistant looks for announcements.
const DISCOVERY_PREFIX: &str = "homeassistant";
/// State changes other than the mains wait this long after the last send:
/// the divider's reading wanders a little all the time.
pub const MIN_GAP_MS: u64 = 10_000;
pub const ONLINE: &str = "online";
pub const OFFLINE: &str = "offline";

/// The device as Home Assistant lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device<'a> {
    /// Stable for the board: its MAC in hex.
    pub id: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    /// The panel, when the device has an address.
    pub url: Option<String>,
}

/// What is fitted and switched on: only that is announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fitted {
    /// Input 2 is built in.
    pub mains2: bool,
    pub divider: bool,
    /// The charge is known: a BMS chosen, or a divider with its pack set.
    pub charge: bool,
}

pub fn state_topic(id: &str) -> String {
    format!("power_monitor/{id}/state")
}

/// Retained "online"; the broker sets "offline" when the device drops off.
pub fn availability_topic(id: &str) -> String {
    format!("power_monitor/{id}/status")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Needs {
    Always,
    Mains2,
    Divider,
    Charge,
}

struct Entity {
    key: &'static str,
    binary: bool,
    name: &'static str,
    unit: Option<&'static str>,
    class: Option<&'static str>,
    needs: Needs,
}

const ENTITIES: [Entity; 4] = [
    Entity {
        key: "mains1",
        binary: true,
        name: "Мережа 1",
        unit: None,
        class: Some("power"),
        needs: Needs::Always,
    },
    Entity {
        key: "mains2",
        binary: true,
        name: "Мережа 2",
        unit: None,
        class: Some("power"),
        needs: Needs::Mains2,
    },
    Entity {
        key: "battery_voltage",
        binary: false,
        name: "Напруга акумулятора",
        unit: Some("V"),
        class: Some("voltage"),
        needs: Needs::Divider,
    },
    Entity {
        key: "battery_soc",
        binary: false,
        name: "Заряд акумулятора",
        unit: Some("%"),
        class: Some("battery"),
        needs: Needs::Charge,
    },
];

/// Every entity's announcement topic and payload; an empty payload takes
/// away one that is not fitted (any more).
pub fn discovery(device: &Device, fitted: &Fitted) -> Vec<(String, String)> {
    ENTITIES
        .iter()
        .map(|entity| {
            let component = if entity.binary {
                "binary_sensor"
            } else {
                "sensor"
            };
            let topic = format!(
                "{DISCOVERY_PREFIX}/{component}/{}/{}/config",
                device.id, entity.key
            );
            let fitted_here = match entity.needs {
                Needs::Always => true,
                Needs::Mains2 => fitted.mains2,
                Needs::Divider => fitted.divider,
                Needs::Charge => fitted.charge,
            };
            let payload = fitted_here.then(|| announce(entity, device));
            (
                topic,
                payload
                    .map(|payload| payload.to_string())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

fn announce(entity: &Entity, device: &Device) -> Value {
    let mut payload = Map::new();
    payload.insert("name".into(), entity.name.into());
    payload.insert(
        "uniq_id".into(),
        format!("{}_{}", device.id, entity.key).into(),
    );
    payload.insert("stat_t".into(), state_topic(device.id).into());
    payload.insert(
        "val_tpl".into(),
        format!("{{{{ value_json.{} }}}}", entity.key).into(),
    );
    payload.insert("avty_t".into(), availability_topic(device.id).into());
    if let Some(class) = entity.class {
        payload.insert("dev_cla".into(), class.into());
    }
    if let Some(unit) = entity.unit {
        payload.insert("unit_of_meas".into(), unit.into());
        payload.insert("stat_cla".into(), "measurement".into());
    }
    if entity.binary {
        payload.insert("pl_on".into(), "on".into());
        payload.insert("pl_off".into(), "off".into());
    }
    let mut about = json!({
        "ids": [format!("power_monitor_{}", device.id)],
        "name": device.name,
        "mdl": "Монітор світла",
        "sw": device.version,
    });
    if let Some(url) = &device.url {
        about["cu"] = url.as_str().into();
    }
    payload.insert("dev".into(), about);
    Value::Object(payload)
}

/// What the entities read: one JSON object, `null` for what is not known.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub json: String,
    /// The mains and the second input, for `Pacer`.
    lines: [Option<PowerState>; 2],
}

pub fn state(snap: &Snapshot) -> State {
    let on_off = |state: Option<PowerState>| {
        state.map(|state| {
            if state == PowerState::Present {
                "on"
            } else {
                "off"
            }
        })
    };
    let mains2 = snap.mains2;
    let state = json!({
        "mains1": on_off(snap.mains),
        "mains2": on_off(mains2),
        "battery_voltage": snap.voltage_mv.map(|mv| round(f64::from(mv) / 1e3, 2)),
        "battery_soc": crate::texts::values::battery_soc(snap),
    });
    State {
        json: state.to_string(),
        lines: [snap.mains, mains2],
    }
}

fn round(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

/// Decides when a state goes out: a change of the mains at once, any other
/// change no sooner than `MIN_GAP_MS` after the last send.
#[derive(Debug, Default)]
pub struct Pacer {
    sent: Option<Sent>,
}

#[derive(Debug)]
struct Sent {
    state: State,
    at_ms: u64,
}

impl Pacer {
    /// Whether `state` should be sent now; if so it counts as sent.
    pub fn due(&mut self, state: &State, now_ms: u64) -> bool {
        let due = match &self.sent {
            None => true,
            Some(sent) if sent.state.lines != state.lines => true,
            Some(sent) => {
                sent.state.json != state.json && now_ms.saturating_sub(sent.at_ms) >= MIN_GAP_MS
            }
        };
        if due {
            self.sent = Some(Sent {
                state: state.clone(),
                at_ms: now_ms,
            });
        }
        due
    }

    /// After a reconnect the broker may have lost nothing, but send anyway.
    pub fn forget(&mut self) {
        self.sent = None;
    }
}

#[cfg(test)]
mod tests;
