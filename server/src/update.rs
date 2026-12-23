//! A build script sends a device the image built for it: through the
//! session, to the panel's own update, as the admin's browser would.

use axum::body::{to_bytes, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use power_core::remote;
use std::sync::PoisonError;

use crate::build::has_build_token;
use crate::relay::{answer_to_response, change, RelayOutcome};
use crate::App;

/// `router` with the image call.
pub(crate) fn routes(router: Router<App>) -> Router<App> {
    router.route("/build/{id}/image", post(send))
}

/// The answer is the panel's. 409: not in a session yet, one is asked for,
/// try again soon.
async fn send(State(app): State<App>, Path(id): Path<String>, request: Request) -> Response {
    if !has_build_token(&app, request.headers()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(image) = to_bytes(request.into_body(), remote::MAX_BODY).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "Завеликий образ");
    };
    if !is_built_for(&image, &id) {
        return refuse(
            StatusCode::BAD_REQUEST,
            "Цей образ зібрано не для цього пристрою",
        );
    }
    let link = app.link(&id);
    let online = link.online();
    match app
        .0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&id)
        .filter(|device| device.secret.is_some())
    {
        Some(device) => device.want_session |= !online,
        None => return refuse(StatusCode::NOT_FOUND, "Немає такого доданого пристрою"),
    }
    if !online {
        app.save();
        return refuse(
            StatusCode::CONFLICT,
            "Пристрій ще не в сеансі, сеанс запитано",
        );
    }
    let kind = Some("application/octet-stream".to_string());
    match change(&link, "/api/ota".to_string(), kind, image).await {
        RelayOutcome::Answer(answer) => answer_to_response(answer),
        RelayOutcome::Ended => refuse(StatusCode::BAD_GATEWAY, "Сеанс завершився"),
        RelayOutcome::Timeout => refuse(StatusCode::GATEWAY_TIMEOUT, "Пристрій не відповів"),
    }
}

/// The id is built into the image next to the secret: another device's
/// image would make this one answer as that one.
fn is_built_for(image: &Bytes, id: &str) -> bool {
    !id.is_empty() && image.windows(id.len()).any(|part| part == id.as_bytes())
}

fn refuse(status: StatusCode, error: &str) -> Response {
    (status, Json(serde_json::json!({ "error": error }))).into_response()
}
