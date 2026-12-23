use super::*;
use autotext::automation::AutomationError;
use autotext::library::{CallError, NoTemplates};

#[test]
fn check_template_valid() {
    assert!(check_template("svitlo", "{mains1=on?Є}", &NoTemplates).is_ok());
}

#[test]
fn check_template_bad_name() {
    assert_eq!(
        check_template("Svitlo", "{mains1}", &NoTemplates),
        Err(TextsError::BadTemplateName("Svitlo".to_string()))
    );
    assert_eq!(
        check_template("", "{mains1}", &NoTemplates),
        Err(TextsError::BadTemplateName("".to_string()))
    );
    assert_eq!(
        check_template("way_too_long_template_name", "{mains1}", &NoTemplates),
        Err(TextsError::BadTemplateName(
            "way_too_long_template_name".to_string()
        ))
    );
}

#[test]
fn check_template_unknown_variable() {
    assert_eq!(
        check_template("test", "{nonexistent}", &NoTemplates),
        Err(TextsError::Template(TemplateError::Unknown))
    );
}

#[test]
fn check_template_call_cycle() {
    let lib = [("a", "{@b}"), ("b", "{@a}")];
    let err = check_template("a", "{@b}", &lib.as_slice());
    assert!(matches!(err, Err(TextsError::Call(CallError::Cycle(_)))));
}

#[test]
fn a_template_may_call_only_itself_or_one_that_exists() {
    assert!(matches!(
        check_template("a", "{@a}", &NoTemplates),
        Err(TextsError::Call(CallError::Cycle(_)))
    ));
    assert_eq!(
        check_template("a", "{@b}", &NoTemplates),
        Err(TextsError::Template(TemplateError::NoTemplate))
    );
}

#[test]
fn automation_form_round_trip() {
    let auto = Automation {
        trigger: Trigger::Step {
            sensor: "battery_soc".to_string(),
            step: 10.0,
        },
        conditions: vec!["mains1=off".to_string(), "battery_soc<50".to_string()],
        action: Action::Send,
        text: "{device}: заряд {battery_soc}%".to_string(),
    };

    let encoded = automation_to_form(&auto);
    let decoded = automation_from_form(&encoded, &NoTemplates, &|_| false).unwrap();
    assert_eq!(decoded, auto);
}

#[test]
fn automation_form_at_trigger() {
    let auto = Automation {
        trigger: Trigger::At {
            minute: 8 * 60 + 30,
        },
        conditions: Vec::new(),
        action: Action::UpdateStatus,
        text: "оновлення".to_string(),
    };

    let encoded = automation_to_form(&auto);
    let decoded = automation_from_form(&encoded, &NoTemplates, &|_| false).unwrap();
    assert_eq!(decoded, auto);
}

#[test]
fn automation_from_form_rejects_bad_input() {
    let err = automation_from_form("on=unknown&do=send&text=hi", &NoTemplates, &|_| false);
    assert!(matches!(err, Err(TextsError::UnknownTrigger(_))));

    let err = automation_from_form(
        "on=step&sensor=unknown&step=5&do=send&text=hi",
        &NoTemplates,
        &|_| false,
    );
    assert!(matches!(
        err,
        Err(TextsError::Automation(AutomationError::UnknownSensor(_)))
    ));
}

#[test]
fn status_config_form_round_trip() {
    let config = StatusConfig {
        every_ms: 120_000,
        important: vec!["mains1".to_string(), "battery_soc".to_string()],
        keep_at_bottom: true,
    };

    let encoded = status_config_to_form(&config);
    assert_eq!(encoded, "every=120&important=mains1%2Cbattery_soc&bottom=1");
    let decoded = status_config_from_form(&encoded).unwrap();
    assert_eq!(decoded, config);
    let floating = StatusConfig {
        keep_at_bottom: false,
        ..config
    };
    assert_eq!(
        status_config_from_form(&status_config_to_form(&floating)),
        Ok(floating)
    );
}

#[test]
fn status_config_from_form_rejects_out_of_range_every() {
    assert_eq!(
        status_config_from_form("every=5&important=mains1&bottom=1"),
        Err(TextsError::StatusEvery)
    );
    assert_eq!(
        status_config_from_form("every=90000&important=mains1&bottom=1"),
        Err(TextsError::StatusEvery)
    );
}

#[test]
fn live_form_round_trip_distinguishing_none_and_empty() {
    let live = Live {
        message_id: 123456789,
        snapshot: vec![
            Some("on".to_string()),
            None,
            Some("".to_string()),
            Some("192.168.1.1".to_string()),
            Some(r"a,b\c\,".to_string()),
        ],
        updated_ms: 50_000,
        at_bottom: true,
    };

    let encoded = live_to_form(&live);
    let decoded = live_from_form(&encoded).unwrap();
    assert_eq!(decoded.message_id, 123456789);
    assert_eq!(decoded.snapshot, live.snapshot);
    assert_eq!(decoded.updated_ms, 0);
    assert!(decoded.at_bottom);
    let floating = Live {
        at_bottom: false,
        ..live
    };
    assert!(!live_from_form(&live_to_form(&floating)).unwrap().at_bottom);
}

#[test]
fn every_trigger_goes_through_its_form_and_back() {
    let sensor = || "battery_soc".to_string();
    let triggers = [
        Trigger::StartUp,
        Trigger::Change { sensor: sensor() },
        Trigger::Becomes {
            sensor: "mains1".to_string(),
            value: "off".to_string(),
        },
        Trigger::Step {
            sensor: sensor(),
            step: 2.5,
        },
        Trigger::Below {
            sensor: sensor(),
            threshold: 20.0,
            hysteresis: 2.0,
        },
        Trigger::Above {
            sensor: sensor(),
            threshold: 90.0,
            hysteresis: 1.5,
        },
        Trigger::At { minute: 0 },
        Trigger::At {
            minute: 23 * 60 + 59,
        },
        Trigger::Every { seconds: 900 },
    ];
    for trigger in triggers {
        let auto = Automation {
            trigger,
            conditions: vec!["mains1=off".to_string()],
            action: Action::Send,
            text: "{device}".to_string(),
        };
        let encoded = automation_to_form(&auto);
        assert_eq!(
            automation_from_form(&encoded, &NoTemplates, &|_| false),
            Ok(auto),
            "{encoded}"
        );
    }
}

#[test]
fn a_form_missing_or_spoiling_a_field_says_which() {
    let read = |body: &str| automation_from_form(body, &NoTemplates, &|_| false).unwrap_err();
    assert_eq!(read("do=send"), TextsError::MissingField("on"));
    for on in ["change", "becomes", "step", "below", "above"] {
        assert_eq!(
            read(&format!("on={on}&step=1&threshold=1&hysteresis=1&do=send")),
            TextsError::MissingField("sensor"),
            "{on}"
        );
    }
    let bad = |text: &str| TextsError::InvalidNumber(text.to_string());
    assert_eq!(read("on=step&sensor=battery_soc&step=x&do=send"), bad("x"));
    assert_eq!(
        read("on=below&sensor=battery_soc&threshold=1&hysteresis=y&do=send"),
        bad("y")
    );
    assert_eq!(
        read("on=above&sensor=battery_soc&threshold=z&hysteresis=1&do=send"),
        bad("z")
    );
    assert_eq!(read("on=every&every=-5&do=send"), bad("-5"));
    for at in ["8", "x:30", "08:y", "24:00", "23:60"] {
        assert_eq!(
            read(&format!("on=at&at={at}&do=send")),
            TextsError::InvalidTime(at.to_string()),
            "{at}"
        );
    }
    assert_eq!(
        read("on=start&do=later"),
        TextsError::UnknownAction("later".to_string())
    );
}
