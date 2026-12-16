//! Brings stored texts up to the current variable names. Runs on the
//! stored strings before they are parsed: an automation naming a variable
//! that no longer exists would otherwise be refused and lost. Running it
//! again changes nothing.

use autotext::condition::name_at;

use crate::form;

/// Variables renamed since: (old, new).
const RENAMED: [(&str, &str); 1] = [("mains", "mains1")];
/// Placeholders dropped since, with the text that stands in for them.
const DROPPED: [(&str, &str); 1] = [("{mains2_name}", "Мережа 2")];
/// Default templates since replaced: an untouched one becomes the new default.
const RETIRED_DEFAULTS: [(&str, &str); 4] = [
    (
        "svitlo",
        "{mains=on?{!mains2=off?Мережа увімкнена ✅}{mains2=off?{mains2_name} вибило ❗}}{mains=off?Мережа вимкнена ❌}{!mains?⚠️ Датчик мережі недоступний}",
    ),
    (
        "svitlo",
        "{mains1=on?{!mains2=off?Мережа увімкнена ✅}{mains2=off?Мережа 2 вимкнена ❗}}{mains1=off?Мережа вимкнена ❌}{!mains1?⚠️ Датчик мережі недоступний}",
    ),
    (
        "svitlo",
        "{mains1=on?{!mains2=off?Мережа увімкнена ✅}{mains2=off?Мережа 2 вимкнена ❗}}{mains1=off?Мережа вимкнена ❌}{!mains1?⚠️ Датчик мережі недоступний}{mains1_was?{mains1=on? (не було {mains1_was})}{mains1=off? (була {mains1_was})}}",
    ),
    (
        crate::texts::library::STATUS_TEMPLATE,
        "{device}: {@svitlo}\n{@battery}{bms_current?\n{@load}}{time?\n\n{@update_time}}",
    ),
];

/// The template `name` as it reads now; `None` when it needs no change.
pub fn template(name: &str, text: &str) -> Option<String> {
    let retired = RETIRED_DEFAULTS
        .iter()
        .any(|&(old_name, old)| old_name == name && old == text);
    let current = super::DEFAULT_TEMPLATES
        .iter()
        .find(|&&(default, _)| default == name);
    let migrated = match (retired, current) {
        (true, Some(&(_, default))) => default.to_string(),
        _ => DROPPED
            .iter()
            .fold(rename_in_text(text), |text, (placeholder, stand_in)| {
                text.replace(placeholder, stand_in)
            }),
    };
    (migrated != text).then_some(migrated)
}

/// A stored automation (form) as it reads now; `None` when it needs no change.
pub fn automation(stored: &str) -> Option<String> {
    let pairs: Vec<(String, String)> = form::parse(stored)
        .into_iter()
        .map(|(field, value)| {
            let value = match field.as_str() {
                "sensor" => renamed(&value).to_string(),
                "if" => rename_in_condition(&value),
                "text" => template("", &value).unwrap_or(value),
                _ => value,
            };
            (field, value)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(field, value)| (field.as_str(), value.as_str()))
        .collect();
    let migrated = form::encode(&borrowed);
    (form::parse(&migrated) != form::parse(stored)).then_some(migrated)
}

/// A stored status configuration (form) as it reads now; `None` when it needs no change.
pub fn status_config(stored: &str) -> Option<String> {
    let pairs: Vec<(String, String)> = form::parse(stored)
        .into_iter()
        .map(|(field, value)| match field.as_str() {
            "important" => {
                let names: Vec<&str> = value.split(',').map(renamed).collect();
                (field, names.join(","))
            }
            _ => (field, value),
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(field, value)| (field.as_str(), value.as_str()))
        .collect();
    let migrated = form::encode(&borrowed);
    (form::parse(&migrated) != form::parse(stored)).then_some(migrated)
}

fn renamed(name: &str) -> &str {
    RENAMED
        .iter()
        .find(|&&(old, _)| old == name)
        .map_or(name, |&(_, new)| new)
}

/// Every `{name…` and `{!name…` in a template; `{@call}` and text are kept.
fn rename_in_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..=at]);
        rest = rename_in_condition_at(&rest[at + 1..], &mut out);
    }
    out.push_str(rest);
    out
}

/// A condition like "mains=on" or "!mains".
fn rename_in_condition(condition: &str) -> String {
    let mut out = String::with_capacity(condition.len());
    let rest = rename_in_condition_at(condition, &mut out);
    out.push_str(rest);
    out
}

/// Writes the optional "!" and the (renamed) name `text` starts with; the rest.
fn rename_in_condition_at<'a>(text: &'a str, out: &mut String) -> &'a str {
    let text = match text.strip_prefix('!') {
        Some(rest) => {
            out.push('!');
            rest
        }
        None => text,
    };
    match name_at(text) {
        Some((name, tail)) => {
            out.push_str(renamed(name));
            tail
        }
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_gets_the_new_names_everywhere_a_variable_is_read() {
        assert_eq!(
            template(
                "custom",
                "{mains}|{mains?a}|{!mains?b}|{mains=on?c}|{!mains=off?d}|{mains2=off?e}|{@mains}|mains"
            ),
            Some("{mains1}|{mains1?a}|{!mains1?b}|{mains1=on?c}|{!mains1=off?d}|{mains2=off?e}|{@mains}|mains".into())
        );
    }

    #[test]
    fn the_dropped_name_of_the_second_input_becomes_plain_text() {
        assert_eq!(
            template("custom", "{mains2_name} вибило"),
            Some("Мережа 2 вибило".into())
        );
    }

    #[test]
    fn an_untouched_old_default_becomes_the_new_one_and_an_edited_one_is_only_renamed() {
        let (_, old) = RETIRED_DEFAULTS[0];
        let (_, new) = crate::texts::DEFAULT_TEMPLATES[0];
        assert_eq!(template("svitlo", old).as_deref(), Some(new));
        assert_eq!(
            template("svitlo", "{mains=on?є}"),
            Some("{mains1=on?є}".into())
        );
    }

    #[test]
    fn every_retired_default_becomes_the_current_one() {
        for (name, old) in RETIRED_DEFAULTS {
            let (_, new) = crate::texts::DEFAULT_TEMPLATES
                .into_iter()
                .find(|&(default, _)| default == name)
                .unwrap();
            assert_eq!(template(name, old).as_deref(), Some(new), "{name}");
        }
        assert_eq!(RETIRED_DEFAULTS.len(), 4, "svitlo twice more, and status");
    }

    #[test]
    fn nothing_to_change_is_none_so_running_twice_writes_once() {
        assert_eq!(
            template("custom", "{mains1=on?є} {mains2} {battery_soc}"),
            None
        );
        let once = template("custom", "{mains}").unwrap();
        assert_eq!(template("custom", &once), None);
    }

    #[test]
    fn an_automation_gets_the_new_names_in_its_sensor_conditions_and_text() {
        let stored = form::encode(&[
            ("on", "change"),
            ("sensor", "mains"),
            ("if", "!mains=off"),
            ("if", "mains2"),
            ("do", "send"),
            ("text", "{mains}"),
        ]);
        let migrated = automation(&stored).unwrap();
        assert_eq!(
            form::parse(&migrated),
            form::parse(&form::encode(&[
                ("on", "change"),
                ("sensor", "mains1"),
                ("if", "!mains1=off"),
                ("if", "mains2"),
                ("do", "send"),
                ("text", "{mains1}")
            ]))
        );
        assert_eq!(automation(&migrated), None);
    }

    #[test]
    fn the_important_list_gets_the_new_names() {
        let stored = form::encode(&[
            ("every", "300"),
            ("important", "mains,mains2"),
            ("bottom", "1"),
        ]);
        let migrated = status_config(&stored).unwrap();
        assert_eq!(
            form::field(&form::parse(&migrated), "important"),
            "mains1,mains2"
        );
        assert_eq!(status_config(&migrated), None);
    }
}
