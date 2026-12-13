//! How the panel sees an automation: its trigger spelled out field by
//! field, beside the form it is saved as.

use autotext::automation::{Action, Automation, Trigger};
use serde_json::{json, Value};

use super::automation_to_form;

/// The automation as the page reads it.
pub fn automation_view(a: &Automation) -> Value {
    let mut view = trigger_view(&a.trigger);
    view["form"] = json!(automation_to_form(a));
    view["if"] = json!(a.conditions);
    view["do"] = json!(match a.action {
        Action::Send => "send",
        Action::UpdateStatus => "status",
    });
    view["text"] = json!(a.text);
    view
}

fn trigger_view(trigger: &Trigger) -> Value {
    match trigger {
        Trigger::StartUp => json!({ "on": "start" }),
        Trigger::Change { sensor } => json!({ "on": "change", "sensor": sensor }),
        Trigger::Becomes { sensor, value } => {
            json!({ "on": "becomes", "sensor": sensor, "value": value })
        }
        Trigger::Step { sensor, step } => json!({ "on": "step", "sensor": sensor, "step": step }),
        Trigger::Below {
            sensor,
            threshold,
            hysteresis,
        } => json!({
            "on": "below", "sensor": sensor, "threshold": threshold, "hysteresis": hysteresis
        }),
        Trigger::Above {
            sensor,
            threshold,
            hysteresis,
        } => json!({
            "on": "above", "sensor": sensor, "threshold": threshold, "hysteresis": hysteresis
        }),
        Trigger::At { minute } => {
            json!({ "on": "at", "at": format!("{:02}:{:02}", minute / 60, minute % 60) })
        }
        Trigger::Every { seconds } => json!({ "on": "every", "every": seconds }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn automation(trigger: Trigger, action: Action) -> Automation {
        Automation {
            trigger,
            conditions: vec!["mains == on".to_string()],
            action,
            text: "{@status}".to_string(),
        }
    }

    #[test]
    fn the_view_carries_the_form_the_conditions_the_action_and_the_text() {
        let a = automation(Trigger::StartUp, Action::Send);
        let view = automation_view(&a);
        assert_eq!(view["on"], "start");
        assert_eq!(view["form"], automation_to_form(&a));
        assert_eq!(view["if"], json!(["mains == on"]));
        assert_eq!(view["do"], "send");
        assert_eq!(view["text"], "{@status}");
        let status = automation(Trigger::StartUp, Action::UpdateStatus);
        assert_eq!(automation_view(&status)["do"], "status");
    }

    #[test]
    fn each_trigger_names_its_own_fields() {
        let sensor = || "battery_soc".to_string();
        let cases = [
            (
                Trigger::Change { sensor: sensor() },
                json!({ "on": "change", "sensor": "battery_soc" }),
            ),
            (
                Trigger::Becomes {
                    sensor: sensor(),
                    value: "off".to_string(),
                },
                json!({ "on": "becomes", "sensor": "battery_soc", "value": "off" }),
            ),
            (
                Trigger::Step {
                    sensor: sensor(),
                    step: 5.0,
                },
                json!({ "on": "step", "sensor": "battery_soc", "step": 5.0 }),
            ),
            (
                Trigger::Below {
                    sensor: sensor(),
                    threshold: 20.0,
                    hysteresis: 2.0,
                },
                json!({ "on": "below", "sensor": "battery_soc", "threshold": 20.0, "hysteresis": 2.0 }),
            ),
            (
                Trigger::Above {
                    sensor: sensor(),
                    threshold: 90.0,
                    hysteresis: 1.0,
                },
                json!({ "on": "above", "sensor": "battery_soc", "threshold": 90.0, "hysteresis": 1.0 }),
            ),
            (
                Trigger::At { minute: 7 * 60 + 5 },
                json!({ "on": "at", "at": "07:05" }),
            ),
            (
                Trigger::Every { seconds: 900 },
                json!({ "on": "every", "every": 900 }),
            ),
        ];
        for (trigger, expected) in cases {
            assert_eq!(trigger_view(&trigger), expected, "{trigger:?}");
        }
    }
}
