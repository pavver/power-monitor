//! The battery: the JK BMS, and the voltage through the divider.

use super::*;

/// The BMS and the voltage divider.
pub(in crate::web) fn battery(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    #[cfg(feature = "bms-jk")]
    bms(server, auth, d)?;
    divider(server, auth, d)
}

/// The JK BMS over Bluetooth.
#[cfg(feature = "bms-jk")]
fn bms(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    // Asking for the values is what keeps the BMS link up: the battery
    // screen polls this while it is open.
    let dev = d.clone();
    get(server, auth, "/api/bms", move || json(&dev.bms.view()))?;

    let dev = d.clone();
    post(server, auth, "/api/bms/scan", move |_| {
        if dev.bms.scan() {
            return json(&"scanning");
        }
        // Bluetooth was not started at start-up: start again with it.
        dev.settings
            .ask_bluetooth_once()
            .map_err(|e| e.to_string())?;
        planned_restart(&dev.settings, &dev.status);
        json(&"restarting")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms", move |body| {
        let battery = Battery::from_form(body).map_err(|e| e.to_string())?;
        dev.settings
            .save_battery(Some(battery))
            .map_err(|e| e.to_string())?;
        dev.bms.forget();
        json(&"saved")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms/forget", move |_| {
        dev.settings.save_battery(None).map_err(|e| e.to_string())?;
        dev.bms.forget();
        json(&"forgotten")
    })
}

/// The battery voltage through the divider, and the pack it is read as.
fn divider(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/divider", move || {
        // `noisy`: the pin wanders, as it does with no divider fitted.
        let pin = dev.voltmeter.pin();
        let noisy = pin.is_some_and(|pin| pin.steady_mv().is_none());
        let spread_mv = pin.map(|pin| pin.spread_mv);
        let voltage_mv = dev.voltmeter.battery_mv();
        let pack = dev.settings.pack();
        let soc = pack.zip(voltage_mv).map(|(pack, mv)| pack.soc(mv));
        let table = pack.map(|pack| pack.table());
        json(&serde_json::json!({
            "divider": dev.settings.divider(), "voltage_mv": voltage_mv, "noisy": noisy, "spread_mv": spread_mv,
            "pack": pack, "soc": soc, "table": table,
        }))
    })?;

    // Both fields empty: no divider fitted. An empty `chemistry`: no pack.
    let dev = d.clone();
    post(server, auth, "/api/divider", move |body| {
        let divider = Divider::from_page(body).map_err(|e| e.to_string())?;
        let pack = Pack::from_form(body).map_err(|e| e.to_string())?;
        dev.settings
            .save_divider(divider)
            .map_err(|e| e.to_string())?;
        dev.settings.save_pack(pack).map_err(|e| e.to_string())?;
        json(&"saved")
    })
}
