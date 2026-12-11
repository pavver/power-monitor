//! The page's side of Home Assistant over MQTT.

use std::sync::Arc;

use power_core::settings::Mqtt;

use super::routes::{Device, Server};
use super::{get, json, post, Auth};

/// Home Assistant over MQTT: the broker and whether the device reports to it.
pub(super) fn routes(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/mqtt", move || {
        json(&dev.settings.mqtt())
    })?;

    let dev = d.clone();
    post(server, auth, "/api/mqtt", move |body| {
        let mqtt =
            Mqtt::from_form_keeping(body, &dev.settings.mqtt()).map_err(|e| e.to_string())?;
        dev.settings.save_mqtt(mqtt).map_err(|e| e.to_string())?;
        json(&"saved")
    })
}
