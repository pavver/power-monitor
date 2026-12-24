//! Templates, automations, and the live status policy.

use super::*;
use crate::web::accept;

/// Templates, automations, and live status policy.
pub(in crate::web) fn texts(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    values(server, auth, d)?;
    overview(server, auth, d)?;
    templates(server, auth, d)?;
    preview(server, auth, d)?;
    automations(server, auth, d)?;
    status(server, auth, d)
}

/// What every value is now, for the page's pickers (missing ones are null).
fn values(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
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
    })
}

/// Everything the texts page shows.
fn overview(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/texts", move || {
        let templates: Vec<serde_json::Value> = dev
            .settings
            .templates()
            .iter()
            .map(|name| {
                let text = dev.settings.template(name).unwrap_or_default();
                serde_json::json!({ "name": name, "text": text })
            })
            .collect();
        let automations: Vec<serde_json::Value> = dev
            .settings
            .automations()
            .iter()
            .map(power_core::texts::automation_view)
            .collect();
        let cfg = dev.settings.status_config();
        json(&serde_json::json!({
            "values": power_core::texts::NAMES,
            "templates": templates,
            "automations": automations,
            "status": {
                "every": cfg.every_ms / 1000,
                "important": cfg.important,
                "bottom": cfg.keep_at_bottom,
            },
            "max_templates": power_core::texts::MAX_TEMPLATES,
            "max_automations": autotext::automation::MAX_AUTOMATIONS,
        }))
    })
}

fn templates(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/template",
        autotext::template::MAX_BYTES,
        Box::new(move |query, body| {
            saved(dev.settings.save_template(&template_name(query)?, body))?;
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
            saved(dev.settings.delete_template(&template_name(query)?))?;
            json(&"deleted")
        }),
    )
}

/// A template rendered with the values of now, checked as saving would.
fn preview(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/template/preview",
        autotext::template::MAX_BYTES,
        Box::new(move |_, body| {
            check_template(&dev, body)?;
            let v = current_values(&dev);
            // As Telegram gets it, and no bigger: see `Fitting`.
            let mut out = String::new();
            let mut fitting = power_core::telegram::Fitting::new(&mut out);
            autotext::template::render_with(body, &v.as_slice(), &*dev.settings, &mut fitting)
                .map_err(|e| e.to_string())?;
            json(&serde_json::json!({ "text": out }))
        }),
    )
}

fn check_template(dev: &Device, body: &str) -> Result<(), String> {
    use power_core::texts::TextsError;
    let known = |var: &str| {
        (!power_core::texts::known(var)).then_some(autotext::template::TemplateError::Unknown)
    };
    autotext::template::validate(body, &known, &|tmpl| dev.settings.has_template(tmpl))
        .map_err(|e| TextsError::Template(e).to_string())?;
    autotext::library::check_calls("", body, &*dev.settings)
        .map_err(|e| TextsError::Call(e).to_string())
}

fn automations(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    accept(
        server,
        auth,
        "/api/automation",
        MAX_FORM,
        Box::new(move |query, body| {
            let index = match form::field(&form::parse(query), "index") {
                "" => None,
                _ => Some(index(query)?),
            };
            saved(dev.settings.save_automation(index, body))?;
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
            saved(dev.settings.delete_automation(index(query)?))?;
            json(&"deleted")
        }),
    )
}

fn status(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    post(server, auth, "/api/status", move |body| {
        saved(dev.settings.save_status_config(body))?;
        json(&"saved")
    })
}

/// The `name` field of the query, which must be given.
fn template_name(query: &str) -> Result<String, String> {
    match form::field(&form::parse(query), "name") {
        "" => Err("Вкажіть назву шаблону.".to_string()),
        name => Ok(name.to_string()),
    }
}

/// The `index` field of the query, a whole number.
fn index(query: &str) -> Result<usize, String> {
    form::field(&form::parse(query), "index")
        .parse()
        .map_err(|_| "Некоректний індекс.".to_string())
}
