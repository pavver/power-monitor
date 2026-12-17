//! Home Assistant over MQTT: the entities the device announces (MQTT
//! discovery), the state they read, and how often it is sent.

use serde_json::{json, Map, Value};

use crate::inverter::{Counters, Reading};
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
    /// The charge is known: a BMS chosen, an inverter, or a divider with
    /// its pack set.
    pub charge: bool,
    /// The inverter's grid phases; 0 without an inverter.
    pub inverter_phases: u8,
}

pub fn state_topic(id: &str) -> String {
    format!("power_monitor/{id}/state")
}

/// The inverter's values: a topic of their own, so a build without one
/// sends none of them.
pub fn inverter_topic(id: &str) -> String {
    format!("power_monitor/{id}/inverter")
}

/// Retained "online"; the broker sets "offline" when the device drops off.
pub fn availability_topic(id: &str) -> String {
    format!("power_monitor/{id}/status")
}

mod entities;

use entities::{Entity, Needs, ENTITIES};

/// Every entity's announcement topic and payload; an empty payload takes
/// away one that is not fitted (any more).
/// Each is made only when taken, so they can go out a few at a time.
pub fn discovery<'a>(
    device: &'a Device,
    fitted: &'a Fitted,
) -> impl Iterator<Item = (String, String)> + 'a {
    ENTITIES
        .iter()
        .map(move |entity| {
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
                Needs::Phase(phase) => fitted.inverter_phases >= phase,
            };
            let payload = fitted_here.then(|| announce(entity, device));
            (
                topic,
                payload
                    .map(|payload| payload.to_string())
                    .unwrap_or_default(),
            )
        })
}

fn announce(entity: &Entity, device: &Device) -> Value {
    let mut payload = Map::new();
    payload.insert("name".into(), entity.name.into());
    payload.insert(
        "uniq_id".into(),
        format!("{}_{}", device.id, entity.key).into(),
    );
    let topic = match entity.needs {
        Needs::Phase(_) => inverter_topic(device.id),
        _ => state_topic(device.id),
    };
    payload.insert("stat_t".into(), topic.into());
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
        let class = if entity.counter {
            "total_increasing"
        } else {
            "measurement"
        };
        payload.insert("stat_cla".into(), class.into());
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

/// What the inverter's entities read; all `null` without a reading.
pub fn inverter_state(reading: Option<&Reading>) -> State {
    let mut values = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        values.insert(key.into(), value.unwrap_or(Value::Null));
    };
    let tenths = |v: u32| round(f64::from(v) / 10.0, 1);
    put("inverter_solar_power", reading.map(|r| r.solar_w.into()));
    put("inverter_grid_power", reading.map(|r| r.grid_w.into()));
    put("inverter_load_power", reading.map(|r| r.load_w.into()));
    put(
        "inverter_battery_power",
        reading.map(|r| r.battery_w.into()),
    );
    let mv = reading.and_then(|r| r.battery_mv);
    put(
        "inverter_battery_voltage",
        mv.map(|mv| round(f64::from(mv) / 1e3, 2).into()),
    );
    let dc = reading.and_then(|r| r.temperature_dc);
    put(
        "inverter_temperature",
        dc.map(|dc| round(f64::from(dc) / 10.0, 1).into()),
    );
    for phase in 0..3 {
        let dv = reading.and_then(|r| r.grid_phase_dv.get(phase).copied());
        put(
            &format!("inverter_grid_voltage_{}", phase + 1),
            dv.map(|dv| tenths(dv).into()),
        );
    }
    let counters = reading.and_then(|r| r.counters);
    let kwh = |wh: fn(&Counters) -> u64| counters.as_ref().map(|c| (wh(c) as f64 / 1e3).into());
    put("inverter_solar_energy", kwh(|c| c.solar_wh));
    put("inverter_bought_energy", kwh(|c| c.bought_wh));
    put("inverter_sold_energy", kwh(|c| c.sold_wh));
    put("inverter_charged_energy", kwh(|c| c.charged_wh));
    put("inverter_discharged_energy", kwh(|c| c.discharged_wh));
    put("inverter_load_energy", kwh(|c| c.load_wh));
    State {
        json: Value::Object(values).to_string(),
        lines: [None, None],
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
