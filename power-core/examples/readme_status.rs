//! The status the README screenshots show, rendered from the default templates
//! by the device's own code, so the picture cannot drift from them.
//!
//!     cargo run -q --example readme_status
//!
//! Prints JSON: the rendered `status`, and the `values` the panel shows for the
//! same battery, which firmware/ui/readme-shots.js puts on the mock device.

use power_core::battery;
use power_core::clock::Local;
use power_core::power::PowerState;
use power_core::texts::{values, Snapshot, DEFAULT_TEMPLATES};

/// A 48 V LiFePO4 pack of 100 Ah at 85 %, carrying a router through an outage.
const BATTERY: battery::Reading = battery::Reading {
    voltage_mv: 53_220,
    soc: 85,
    remaining_mah: 85_000,
    capacity_mah: 100_000,
    current_ma: -1_500,
    power_mw: -80_000,
};

fn main() {
    let snapshot = Snapshot {
        device: "Дім",
        mains: Some(PowerState::Present),
        mains2: Some(PowerState::Present),
        mains1_was_ms: None,
        ip: Some("192.168.1.50"),
        voltage_mv: None,
        bms: Some(&BATTERY),
        pack: None,
        local: Some(Local::new(2026, 12, 13, 14, 30)),
        inverter: None,
        yesterday: None,
    };
    let values = values(&snapshot);
    let slice = values.as_slice();
    let status = DEFAULT_TEMPLATES
        .iter()
        .find(|(name, _)| *name == "status")
        .map(|(_, text)| *text)
        .expect("the default status template");
    let mut out = String::new();
    autotext::template::render_with(status, &slice, &DEFAULT_TEMPLATES, &mut out)
        .expect("the default status renders");
    let shown: serde_json::Map<String, serde_json::Value> = slice
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), (*value)?.into())))
        .collect();
    println!("{}", serde_json::json!({ "status": out, "values": shown }));
}
