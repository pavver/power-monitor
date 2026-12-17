//! The battery: the BMS, and the voltage through the divider.

use super::*;

/// The BMS and the voltage divider.
pub(in crate::web) fn battery(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    #[cfg(any(bms, feature = "bms-probe"))]
    search(server, auth, d)?;
    #[cfg(bms)]
    bms(server, auth, d)?;
    #[cfg(feature = "bms-felicity")]
    felicity(server, auth, d)?;
    #[cfg(wired_bms)]
    wired(server, auth, d)?;
    divider(server, auth, d)
}

/// A wired BMS: only its values; the wire chose it.
#[cfg(wired_bms)]
fn wired(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/bms", move || json(&dev.bms.view()))
}

/// The BMS screen and the search for BMS nearby, which says which kind each is.
#[cfg(any(bms, feature = "bms-probe"))]
fn search(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    // Asking for the values is what keeps the BMS link up: the battery
    // screen polls this while it is open.
    let dev = d.clone();
    get(server, auth, "/api/bms", move || json(&dev.bms.view()))?;

    let dev = d.clone();
    post(server, auth, "/api/bms/scan", move |_| {
        json(&dev.bms.scan()?)
    })
}

/// The BMS to read: choosing it and forgetting it.
#[cfg(bms)]
fn bms(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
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

/// A Felicity battery: the search, choosing one, giving one the home network.
#[cfg(feature = "bms-felicity")]
fn felicity(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/bms", move || json(&dev.bms.view()))?;

    let dev = d.clone();
    post(server, auth, "/api/bms/scan", move |_| {
        json(&dev.bms.scan()?)
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms", move |body| {
        let saved = power_core::felicity::Saved::from_form(body).ok_or("це не батарея Felicity")?;
        dev.bms.choose(Some(saved))?;
        json(&"saved")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms/forget", move |_| {
        dev.bms.choose(None)?;
        json(&"forgotten")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms/join", move |body| {
        let fields = power_core::form::parse(body);
        dev.bms.join(power_core::form::field(&fields, "serial"))?;
        json(&"joining")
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
