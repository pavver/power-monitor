//! Serialization and validation for templates, automations, and status policies.

use autotext::automation::{Action, Automation, Trigger};
use autotext::library::{self, Library};
use autotext::status::{Live, StatusConfig};
use autotext::template::{self, TemplateError};

use crate::form;
pub use crate::texts::error::TextsError;
use crate::texts::values;

/// Checks that `name` and `text` form a valid template suitable for saving.
pub fn check_template(name: &str, text: &str, library: &dyn Library) -> Result<(), TextsError> {
    if !library::template_name(name) {
        return Err(TextsError::BadTemplateName(name.to_string()));
    }
    template::validate(
        text,
        &|var| {
            if values::known(var) {
                None
            } else {
                Some(TemplateError::Unknown)
            }
        },
        &|tmpl| tmpl == name || library.read(tmpl, &mut |_| {}),
    )
    .map_err(TextsError::Template)?;

    library::check_calls(name, text, library).map_err(TextsError::Call)?;
    Ok(())
}

/// Encodes an automation into form-urlencoded format.
///
/// Conditions are represented by repeating the `if` field.
pub fn automation_to_form(a: &Automation) -> String {
    let mut pairs = trigger_fields(&a.trigger);
    for cond in &a.conditions {
        pairs.push(("if", cond.clone()));
    }
    let do_str = match a.action {
        Action::Send => "send",
        Action::UpdateStatus => "status",
    };
    pairs.push(("do", do_str.to_string()));
    pairs.push(("text", a.text.clone()));

    let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    form::encode(&borrowed)
}

/// The `on` field and the trigger's own, as `trigger_from_form` reads them.
fn trigger_fields(trigger: &Trigger) -> Vec<(&'static str, String)> {
    let on =
        |kind: &str, sensor: &str| vec![("on", kind.to_string()), ("sensor", sensor.to_string())];
    let bounds = |kind, sensor, threshold: &f64, hysteresis: &f64| {
        let mut fields = on(kind, sensor);
        fields.push(("threshold", threshold.to_string()));
        fields.push(("hysteresis", hysteresis.to_string()));
        fields
    };
    match trigger {
        Trigger::StartUp => vec![("on", "start".to_string())],
        Trigger::Change { sensor } => on("change", sensor),
        Trigger::Becomes { sensor, value } => {
            [on("becomes", sensor), vec![("value", value.clone())]].concat()
        }
        Trigger::Step { sensor, step } => {
            [on("step", sensor), vec![("step", step.to_string())]].concat()
        }
        Trigger::Below {
            sensor,
            threshold,
            hysteresis,
        } => bounds("below", sensor, threshold, hysteresis),
        Trigger::Above {
            sensor,
            threshold,
            hysteresis,
        } => bounds("above", sensor, threshold, hysteresis),
        Trigger::At { minute } => vec![
            ("on", "at".to_string()),
            ("at", format!("{:02}:{:02}", minute / 60, minute % 60)),
        ],
        Trigger::Every { seconds } => {
            vec![("on", "every".to_string()), ("every", seconds.to_string())]
        }
    }
}

/// Parses and validates an automation rule from form-urlencoded body.
pub fn automation_from_form(
    body: &str,
    library: &dyn Library,
    has_template: &dyn Fn(&str) -> bool,
) -> Result<Automation, TextsError> {
    let pairs = form::parse(body);
    let automation = Automation {
        trigger: trigger_from_form(&pairs)?,
        conditions: pairs
            .iter()
            .filter(|(k, _)| k == "if")
            .map(|(_, v)| v.clone())
            .collect(),
        action: action_from_form(form::field(&pairs, "do"))?,
        text: form::field(&pairs, "text").to_string(),
    };
    check_automation(&automation, library, has_template)?;
    Ok(automation)
}

/// The `on` field and the fields that trigger needs.
fn trigger_from_form(pairs: &[(String, String)]) -> Result<Trigger, TextsError> {
    let field = |name: &'static str| form::field(pairs, name);
    match field("on") {
        "" => Err(TextsError::MissingField("on")),
        "start" => Ok(Trigger::StartUp),
        "at" => Ok(Trigger::At {
            minute: minute_of_day(field("at"))?,
        }),
        "every" => Ok(Trigger::Every {
            seconds: number(pairs, "every")?,
        }),
        on => sensor_trigger(on, pairs),
    }
}

/// A trigger on a sensor: the `sensor` field, and the ones its kind needs.
fn sensor_trigger(on: &str, pairs: &[(String, String)]) -> Result<Trigger, TextsError> {
    let sensor = || required_sensor(pairs);
    Ok(match on {
        "change" => Trigger::Change { sensor: sensor()? },
        "becomes" => Trigger::Becomes {
            sensor: sensor()?,
            value: form::field(pairs, "value").to_string(),
        },
        "step" => Trigger::Step {
            sensor: sensor()?,
            step: number(pairs, "step")?,
        },
        "below" | "above" => {
            let (sensor, threshold, hysteresis) = (
                sensor()?,
                number(pairs, "threshold")?,
                number(pairs, "hysteresis")?,
            );
            if on == "below" {
                Trigger::Below {
                    sensor,
                    threshold,
                    hysteresis,
                }
            } else {
                Trigger::Above {
                    sensor,
                    threshold,
                    hysteresis,
                }
            }
        }
        other => return Err(TextsError::UnknownTrigger(other.to_string())),
    })
}

/// The trigger's sensor, which every sensor trigger names.
fn required_sensor(pairs: &[(String, String)]) -> Result<String, TextsError> {
    match form::field(pairs, "sensor") {
        "" => Err(TextsError::MissingField("sensor")),
        sensor => Ok(sensor.to_string()),
    }
}

/// The form's field `name` as a number.
fn number<T: std::str::FromStr>(pairs: &[(String, String)], name: &str) -> Result<T, TextsError> {
    let text = form::field(pairs, name);
    text.parse()
        .map_err(|_| TextsError::InvalidNumber(text.to_string()))
}

/// `ГГ:ХХ` as minutes since midnight.
fn minute_of_day(text: &str) -> Result<u16, TextsError> {
    let invalid = || TextsError::InvalidTime(text.to_string());
    let (hours, minutes) = text.split_once(':').ok_or_else(invalid)?;
    let hours: u16 = hours.parse().map_err(|_| invalid())?;
    let minutes: u16 = minutes.parse().map_err(|_| invalid())?;
    if hours >= 24 || minutes >= 60 {
        return Err(invalid());
    }
    Ok(hours * 60 + minutes)
}

fn action_from_form(field: &str) -> Result<Action, TextsError> {
    match field {
        "send" => Ok(Action::Send),
        "status" => Ok(Action::UpdateStatus),
        other => Err(TextsError::UnknownAction(other.to_string())),
    }
}

/// The automation's sensors, its text's values, and the templates it calls.
fn check_automation(
    automation: &Automation,
    library: &dyn Library,
    has_template: &dyn Fn(&str) -> bool,
) -> Result<(), TextsError> {
    autotext::automation::validate(automation, &values::known).map_err(TextsError::Automation)?;
    let known = |var: &str| (!values::known(var)).then_some(TemplateError::Unknown);
    template::validate(&automation.text, &known, has_template).map_err(TextsError::Template)?;
    library::check_calls("", &automation.text, library).map_err(TextsError::Call)
}

/// Encodes a `StatusConfig` into form-urlencoded format.
pub fn status_config_to_form(config: &StatusConfig) -> String {
    let every_secs = (config.every_ms / 1000).to_string();
    let important_str = config.important.join(",");
    let bottom_str = if config.keep_at_bottom { "1" } else { "0" };
    form::encode(&[
        ("every", &every_secs),
        ("important", &important_str),
        ("bottom", bottom_str),
    ])
}

/// Parses and validates a `StatusConfig` from form-urlencoded format.
pub fn status_config_from_form(body: &str) -> Result<StatusConfig, TextsError> {
    let pairs = form::parse(body);
    let every_str = form::field(&pairs, "every");
    let secs: u64 = every_str.parse().map_err(|_| TextsError::StatusEvery)?;
    if !(10..=86400).contains(&secs) {
        return Err(TextsError::StatusEvery);
    }
    let every_ms = secs * 1000;

    let important_str = form::field(&pairs, "important");
    let important: Vec<String> = if important_str.is_empty() {
        Vec::new()
    } else {
        let list: Vec<String> = important_str
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for item in &list {
            if !values::known(item) {
                return Err(TextsError::UnknownSensor(item.clone()));
            }
        }
        list
    };

    let bottom_str = form::field(&pairs, "bottom");
    let keep_at_bottom = match bottom_str {
        "1" | "true" => true,
        "0" | "false" => false,
        _ => return Err(TextsError::InvalidLiveBottom),
    };

    Ok(StatusConfig {
        every_ms,
        important,
        keep_at_bottom,
    })
}

/// Encodes `Live` status state into form-urlencoded format.
pub fn live_to_form(live: &Live) -> String {
    let id_str = live.message_id.to_string();
    let snap_str = snapshot_to_str(&live.snapshot);
    let bottom_str = if live.at_bottom { "1" } else { "0" };
    form::encode(&[("id", &id_str), ("snap", &snap_str), ("bottom", bottom_str)])
}

/// Parses and restores `Live` status state from form-urlencoded format.
pub fn live_from_form(body: &str) -> Result<Live, TextsError> {
    let pairs = form::parse(body);
    let id_str = form::field(&pairs, "id");
    let message_id: i64 = id_str.parse().map_err(|_| TextsError::InvalidLiveId)?;

    let snap_str = form::field(&pairs, "snap");
    let snapshot = str_to_snapshot(snap_str)?;

    let bottom_str = form::field(&pairs, "bottom");
    let at_bottom = match bottom_str {
        "1" | "true" => true,
        "0" | "false" => false,
        _ => return Err(TextsError::InvalidLiveBottom),
    };

    Ok(Live {
        message_id,
        snapshot,
        updated_ms: 0,
        at_bottom,
    })
}

fn snapshot_to_str(snap: &[Option<String>]) -> String {
    snap.iter()
        .map(|item| match item {
            None => "-".to_string(),
            Some(s) => format!("+{}", s.replace('\\', "\\\\").replace(',', "\\,")),
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn str_to_snapshot(s: &str) -> Result<Vec<Option<String>>, TextsError> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ',' {
            items.push(parse_snap_item(&current)?);
            current.clear();
        } else {
            current.push(ch);
        }
    }
    items.push(parse_snap_item(&current)?);
    Ok(items)
}

fn parse_snap_item(s: &str) -> Result<Option<String>, TextsError> {
    if s == "-" {
        Ok(None)
    } else if let Some(val) = s.strip_prefix('+') {
        Ok(Some(val.to_string()))
    } else {
        Err(TextsError::InvalidNumber(format!(
            "некоректний елемент знімку: {s}"
        )))
    }
}

#[cfg(test)]
mod tests;
