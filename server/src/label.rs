//! The admin's own name and note for a device: kept here only, never sent
//! to the device, which keeps calling itself what its settings say.

use axum::extract::{Form, Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use serde::Deserialize;
use std::sync::PoisonError;

use crate::admin::{login_first, ok, unknown_device};
use crate::App;

pub(crate) const LABEL_MAX: usize = 64;
pub(crate) const NOTE_MAX: usize = 500;

pub(crate) fn routes(router: Router<App>) -> Router<App> {
    router.route("/admin/devices/{id}/label", post(set))
}

#[derive(Deserialize)]
struct LabelForm {
    #[serde(default)]
    label: String,
    #[serde(default)]
    note: String,
}

/// `text` trimmed, without control characters other than line breaks, at most `max` characters.
pub(crate) fn clean(text: &str, max: usize) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(max)
        .collect()
}

async fn set(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<LabelForm>,
) -> Response {
    if !app.is_admin(&headers) {
        return login_first();
    }
    match app
        .0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&id)
    {
        Some(device) => {
            device.label = clean(&form.label, LABEL_MAX);
            device.note = clean(&form.note, NOTE_MAX);
        }
        None => return unknown_device(),
    }
    app.save();
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_trimmed_kept_to_its_length_and_free_of_control_characters() {
        assert_eq!(clean("  Дача \t", 64), "Дача");
        assert_eq!(clean("а\u{7}б\nв", 64), "аб\nв");
        assert_eq!(clean(&"я".repeat(100), 64).chars().count(), 64);
    }
}
