//! Error types for templates, automations, and live status policies.

use std::fmt;

use autotext::automation::{AutomationError, MAX_AUTOMATIONS};
use autotext::library::CallError;
use autotext::template::TemplateError;

use super::MAX_TEMPLATES;

/// Validation and parsing errors for texts, automations, and status policies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextsError {
    Template(TemplateError),
    Call(CallError),
    Automation(AutomationError),
    BadTemplateName(String),
    MissingField(&'static str),
    UnknownTrigger(String),
    UnknownAction(String),
    InvalidNumber(String),
    InvalidTime(String),
    StatusEvery,
    UnknownSensor(String),
    InvalidLiveId,
    InvalidLiveBottom,
    TooManyTemplates,
    TooManyAutomations,
    TemplateNotFound(String),
    TemplateInUse { name: String, callers: Vec<String> },
}

impl fmt::Display for TextsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Template(e) => write!(f, "{e}"),
            Self::Call(e) => write!(f, "{e}"),
            Self::Automation(e) => write!(f, "{e}"),
            Self::BadTemplateName(name) => {
                write!(f, "неприпустима назва шаблону '{name}': латинські малі літери, цифри та _, до 15 символів")
            }
            Self::MissingField(field) => write!(f, "відсутнє обов'язкове поле: {field}"),
            Self::UnknownTrigger(trig) => write!(f, "невідомий тригер: {trig}"),
            Self::UnknownAction(act) => write!(f, "невідома дія: {act}"),
            Self::InvalidNumber(s) => write!(f, "некоректне число: {s}"),
            Self::InvalidTime(s) => write!(
                f,
                "некоректний час '{s}', очікується ГГ:ХХ (наприклад 08:30)"
            ),
            Self::StatusEvery => write!(
                f,
                "інтервал оновлення статусу має бути від 10 до 86400 секунд"
            ),
            Self::UnknownSensor(s) => write!(f, "невідомий сенсор: {s}"),
            Self::InvalidLiveId => write!(f, "некоректний ідентифікатор повідомлення"),
            Self::InvalidLiveBottom => write!(f, "некоректне значення bottom (очікується 0 або 1)"),
            Self::TooManyTemplates => write!(
                f,
                "досягнуто ліміт кількості шаблонів (максимум {MAX_TEMPLATES})"
            ),
            Self::TooManyAutomations => write!(
                f,
                "досягнуто ліміт кількості автоматизацій (максимум {MAX_AUTOMATIONS})"
            ),
            Self::TemplateNotFound(name) => write!(f, "шаблон '{name}' не знайдено"),
            Self::TemplateInUse { name, callers } => {
                write!(
                    f,
                    "неможливо видалити шаблон '{name}', його використовують: {}",
                    callers.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for TextsError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_tells_the_owner_what_to_fix() {
        let cases = [
            (
                TextsError::BadTemplateName("A".into()),
                "неприпустима назва шаблону 'A'",
            ),
            (
                TextsError::MissingField("index"),
                "відсутнє обов'язкове поле: index",
            ),
            (
                TextsError::UnknownTrigger("x".into()),
                "невідомий тригер: x",
            ),
            (TextsError::UnknownAction("y".into()), "невідома дія: y"),
            (TextsError::InvalidNumber("z".into()), "некоректне число: z"),
            (
                TextsError::InvalidTime("25:00".into()),
                "некоректний час '25:00'",
            ),
            (TextsError::StatusEvery, "від 10 до 86400 секунд"),
            (TextsError::UnknownSensor("s".into()), "невідомий сенсор: s"),
            (
                TextsError::InvalidLiveId,
                "некоректний ідентифікатор повідомлення",
            ),
            (TextsError::InvalidLiveBottom, "очікується 0 або 1"),
            (TextsError::TooManyTemplates, "шаблонів (максимум 32)"),
            (
                TextsError::TooManyAutomations,
                "автоматизацій (максимум 16)",
            ),
            (
                TextsError::TemplateNotFound("t".into()),
                "шаблон 't' не знайдено",
            ),
            (
                TextsError::TemplateInUse {
                    name: "t".into(),
                    callers: vec!["a".into(), "b".into()],
                },
                "шаблон 't', його використовують: a, b",
            ),
            (
                TextsError::Template(TemplateError::Unknown),
                &TemplateError::Unknown.to_string(),
            ),
        ];
        for (error, part) in cases {
            let text = error.to_string();
            assert!(text.contains(part), "{error:?}: {text}");
        }
    }
}
