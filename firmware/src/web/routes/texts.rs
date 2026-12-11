//! Templates, automations, and the live status policy.

use super::*;

fn automation_view(a: &autotext::automation::Automation) -> serde_json::Value {
    use autotext::automation::{Action, Trigger};
    let form = power_core::texts::automation_to_form(a);
    let mut obj = serde_json::Map::new();
    obj.insert("form".to_string(), serde_json::Value::String(form));
    match &a.trigger {
        Trigger::StartUp => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("start".to_string()),
            );
        }
        Trigger::Change { sensor } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("change".to_string()),
            );
            obj.insert(
                "sensor".to_string(),
                serde_json::Value::String(sensor.clone()),
            );
        }
        Trigger::Becomes { sensor, value } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("becomes".to_string()),
            );
            obj.insert(
                "sensor".to_string(),
                serde_json::Value::String(sensor.clone()),
            );
            obj.insert(
                "value".to_string(),
                serde_json::Value::String(value.clone()),
            );
        }
        Trigger::Step { sensor, step } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("step".to_string()),
            );
            obj.insert(
                "sensor".to_string(),
                serde_json::Value::String(sensor.clone()),
            );
            obj.insert("step".to_string(), serde_json::json!(step));
        }
        Trigger::Below {
            sensor,
            threshold,
            hysteresis,
        } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("below".to_string()),
            );
            obj.insert(
                "sensor".to_string(),
                serde_json::Value::String(sensor.clone()),
            );
            obj.insert("threshold".to_string(), serde_json::json!(threshold));
            obj.insert("hysteresis".to_string(), serde_json::json!(hysteresis));
        }
        Trigger::Above {
            sensor,
            threshold,
            hysteresis,
        } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("above".to_string()),
            );
            obj.insert(
                "sensor".to_string(),
                serde_json::Value::String(sensor.clone()),
            );
            obj.insert("threshold".to_string(), serde_json::json!(threshold));
            obj.insert("hysteresis".to_string(), serde_json::json!(hysteresis));
        }
        Trigger::At { minute } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("at".to_string()),
            );
            obj.insert(
                "at".to_string(),
                serde_json::Value::String(format!("{:02}:{:02}", minute / 60, minute % 60)),
            );
        }
        Trigger::Every { seconds } => {
            obj.insert(
                "on".to_string(),
                serde_json::Value::String("every".to_string()),
            );
            obj.insert("every".to_string(), serde_json::json!(seconds));
        }
    }
    obj.insert("if".to_string(), serde_json::json!(a.conditions));
    let do_str = match a.action {
        Action::Send => "send",
        Action::UpdateStatus => "status",
    };
    obj.insert(
        "do".to_string(),
        serde_json::Value::String(do_str.to_string()),
    );
    obj.insert(
        "text".to_string(),
        serde_json::Value::String(a.text.clone()),
    );
    serde_json::Value::Object(obj)
}

/// Templates, automations, and live status policy.
pub(in crate::web) fn texts(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    let dev = d.clone();
    // What every value is now, for the page's pickers (missing ones are null).
    get(server, auth, "/api/system", || json(&crate::system::view()))?;
    get(server, auth, "/api/values", move || {
        let values = current_values(&dev);
        let map: serde_json::Map<String, serde_json::Value> = values
            .as_slice()
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string(),
                    value.map_or(serde_json::Value::Null, |v| v.into()),
                )
            })
            .collect();
        json(&map)
    })?;

    let dev = d.clone();
    get(server, auth, "/api/texts", move || {
        let tmpl_names = dev.settings.templates();
        let mut templates = Vec::with_capacity(tmpl_names.len());
        for name in &tmpl_names {
            let text = dev.settings.template(name).unwrap_or_default();
            templates.push(serde_json::json!({ "name": name, "text": text }));
        }

        let autos = dev.settings.automations();
        let automations: Vec<serde_json::Value> = autos.iter().map(automation_view).collect();

        let cfg = dev.settings.status_config();
        let status = serde_json::json!({
            "every": cfg.every_ms / 1000,
            "important": cfg.important,
            "bottom": cfg.keep_at_bottom,
        });

        json(&serde_json::json!({
            "values": power_core::texts::NAMES,
            "templates": templates,
            "automations": automations,
            "status": status,
            "max_templates": power_core::texts::MAX_TEMPLATES,
            "max_automations": autotext::automation::MAX_AUTOMATIONS,
        }))
    })?;

    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/template",
        autotext::template::MAX_BYTES,
        Box::new(move |query, body| {
            let pairs = form::parse(query);
            let name = form::field(&pairs, "name");
            if name.is_empty() {
                return Err("Вкажіть назву шаблону.".to_string());
            }
            dev.settings
                .save_template(name, body)
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            json(&"saved")
        }),
    )?;

    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/template/delete",
        autotext::template::MAX_BYTES,
        Box::new(move |query, _| {
            let pairs = form::parse(query);
            let name = form::field(&pairs, "name");
            if name.is_empty() {
                return Err("Вкажіть назву шаблону.".to_string());
            }
            dev.settings
                .delete_template(name)
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            json(&"deleted")
        }),
    )?;

    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/template/preview",
        autotext::template::MAX_BYTES,
        Box::new(move |_, body| {
            autotext::template::validate(
                body,
                &|var| {
                    if power_core::texts::known(var) {
                        None
                    } else {
                        Some(autotext::template::TemplateError::Unknown)
                    }
                },
                &|tmpl| dev.settings.has_template(tmpl),
            )
            .map_err(|e| power_core::texts::TextsError::Template(e).to_string())?;

            autotext::library::check_calls("", body, &*dev.settings)
                .map_err(|e| power_core::texts::TextsError::Call(e).to_string())?;

            let v = current_values(&dev);
            let mut out = String::new();
            autotext::template::render_with(body, &v.as_slice(), &*dev.settings, &mut out)
                .map_err(|e| e.to_string())?;
            json(&serde_json::json!({ "text": out }))
        }),
    )?;

    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/automation",
        MAX_FORM,
        Box::new(move |query, body| {
            let pairs = form::parse(query);
            let index_str = form::field(&pairs, "index");
            let index = if index_str.is_empty() {
                None
            } else {
                Some(
                    index_str
                        .parse::<usize>()
                        .map_err(|_| "Некоректний індекс.".to_string())?,
                )
            };
            dev.settings
                .save_automation(index, body)
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            json(&"saved")
        }),
    )?;

    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/automation/delete",
        MAX_FORM,
        Box::new(move |query, _| {
            let pairs = form::parse(query);
            let index_str = form::field(&pairs, "index");
            let index = index_str
                .parse::<usize>()
                .map_err(|_| "Некоректний індекс.".to_string())?;
            dev.settings
                .delete_automation(index)
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            json(&"deleted")
        }),
    )?;

    let dev = d.clone();
    post(server, auth, "/api/status", move |body| {
        dev.settings
            .save_status_config(body)
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        json(&"saved")
    })?;

    Ok(())
}
