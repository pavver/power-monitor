//! A device's journal (the server's `journal`): what its check-ins said,
//! such as why it started or how it crashed, each with when it first and
//! last came.

use leptos::prelude::*;
use operator_ui::prelude::*;
use serde::Deserialize;
use wasm_bindgen::JsValue;

use crate::api::{self, Reply};
use crate::model::DeviceItem;
use crate::state::Admin;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    pub text: String,
    /// Unix seconds.
    pub first: u64,
    pub last: u64,
}

/// The journal on show: whose, and its entries, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub title: String,
    pub entries: Vec<Entry>,
}

/// The button that opens `device`'s journal.
#[component]
pub fn JournalButton(admin: Admin, device: DeviceItem) -> impl IntoView {
    view! {
        <ActionButton
            text=Signal::stored("Журнал".to_string())
            on_click=AsyncAction::new(move |()| open(admin, device.clone()))
        />
    }
}

async fn open(admin: Admin, device: DeviceItem) -> ActionResult {
    let path = format!("/admin/api/devices/{}/journal", device.id);
    match api::get(&path).await {
        Reply::Ok(body) => match serde_json::from_value::<Vec<Entry>>(body) {
            Ok(entries) => {
                admin.journal.set(Some(Shown {
                    title: format!("Журнал: {}", device.display_name()),
                    entries,
                }));
                ActionResult::Success
            }
            Err(error) => ActionResult::Error(Some(format!("Журнал не прочитано: {error}"))),
        },
        Reply::Login => {
            admin.show_login();
            ActionResult::Error(Some("Потрібно увійти знову".to_string()))
        }
        Reply::Failed(error) => ActionResult::Error(error),
    }
}

/// The journal on show; above the list, which is rebuilt at every refresh.
#[component]
pub fn JournalView(admin: Admin) -> impl IntoView {
    move || {
        let shown = admin.journal.get()?;
        let entries = if shown.entries.is_empty() {
            view! {
                <EmptyState
                    title="Записів ще немає".to_string()
                    description="Пристрій пише сюди з першої перевірки на прошивці, що вміє це.".to_string()
                    compact=true
                />
            }
            .into_any()
        } else {
            let rows = shown
                .entries
                .into_iter()
                .map(|entry| {
                    let when = span(&local_time(entry.first), &local_time(entry.last));
                    view! { <Property label=when value=Signal::stored(entry.text) copyable=true/> }
                })
                .collect_view();
            view! { <PropertyList>{rows}</PropertyList> }.into_any()
        };
        Some(view! {
            <div class="admin-card admin-add admin-label-form">
                <span class="admin-devhead-title">{shown.title}</span>
                {entries}
                <div class="admin-actions">
                    <ActionButton
                        text=Signal::stored("Закрити".to_string())
                        on_click=AsyncAction::new(move |()| {
                            admin.journal.set(None);
                            async move { ActionResult::Success }
                        })
                    />
                </div>
            </div>
        })
    }
}

/// `seconds` (Unix) as the browser's local day and time.
fn local_time(seconds: u64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds as f64 * 1000.0));
    format!(
        "{:02}.{:02} {:02}:{:02}",
        date.get_date(),
        date.get_month() + 1,
        date.get_hours(),
        date.get_minutes()
    )
}

/// When an entry came: once, or from its first time to its last.
fn span(first: &str, last: &str) -> String {
    if first == last {
        first.to_string()
    } else {
        format!("{first} – {last}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_seen_once_shows_one_time() {
        assert_eq!(span("22.12 16:00", "22.12 16:00"), "22.12 16:00");
    }

    #[test]
    fn an_entry_seen_again_shows_its_first_and_last_time() {
        assert_eq!(
            span("22.12 16:00", "22.12 18:28"),
            "22.12 16:00 – 22.12 18:28"
        );
    }
}
