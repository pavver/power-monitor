//! Devices the admin adds, and their builds. The server makes the id and
//! the secret; the admin gives what the board has (divider, input 2) and,
//! optionally, the settings to build in for the installer (the preset). The
//! build's variables are then on the admin page and, for a build script,
//! at `/build/{id}` with the build token the server made for itself. With
//! that token a build script can also add a device, change its build and
//! send it the image (`update`).

use axum::extract::{Form, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::collections::{BTreeMap, HashMap};
use std::sync::PoisonError;

use power_core::build::Build;
use power_core::features::Set;
use power_core::pack::Pack;
use power_core::pins::Pins;
use power_core::preset::{self, Preset};
use power_core::remote::{Identity, Server};
use power_core::settings::Divider;
use serde::{Deserialize, Serialize};

use crate::{random_hex, same, App, Device};

pub(crate) fn routes(router: Router<App>) -> Router<App> {
    router
        .route("/admin/devices", post(add))
        .route("/admin/devices/{id}/build", post(change))
        .route("/admin/api/build-token", get(show_token))
        .route("/build/{id}", get(env_file))
}

/// What the admin said the board has; with the server and the device's
/// identity it makes the build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Parts {
    /// `None`: the divider on sheet 1.
    #[serde(default)]
    divider: Option<(u32, u32)>,
    #[serde(default)]
    mains2: bool,
    /// Mains 1, mains 2, battery; `None`: the breadboard's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pins: Option<(u8, u8, u8)>,
    /// Chemistry and cells of the pack without a BMS; `None`: no estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pack: Option<(String, u8)>,
    /// The preset's variables that were given, by name; checked when given.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    preset: BTreeMap<String, String>,
    /// The features, as `Set::list` gives them; `None`: all of them, as
    /// every board had before features.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    features: Option<String>,
}

#[derive(Deserialize, Default)]
struct AddForm {
    #[serde(default)]
    label: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    divider_top_ohm: String,
    #[serde(default)]
    divider_bottom_ohm: String,
    #[serde(default)]
    mains2: String,
    #[serde(default)]
    pin_mains1: String,
    #[serde(default)]
    pin_mains2: String,
    #[serde(default)]
    pin_battery: String,
    #[serde(default)]
    pack_chemistry: String,
    #[serde(default)]
    pack_cells: String,
    /// The features, comma-separated; empty: none; left out (a form from
    /// before features): all of them.
    #[serde(default)]
    features: Option<String>,
    /// The preset's variables, as lower-case fields (`wifi_ssid`, …).
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

impl Parts {
    /// Both divider fields or neither, and a preset the firmware's build
    /// takes: checked as that build does.
    fn from_form(form: &AddForm) -> Result<Self, String> {
        let field = |value: &str| {
            Some(value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let (top, bottom) = (
            field(&form.divider_top_ohm),
            field(&form.divider_bottom_ohm),
        );
        let divider = match (&top, &bottom) {
            (None, None) => None,
            _ => {
                let divider = Divider::built_in(top.as_deref(), bottom.as_deref())?;
                Some((divider.top_ohm(), divider.bottom_ohm()))
            }
        };
        let pins = Pins::built_in(
            field(&form.pin_mains1).as_deref(),
            field(&form.pin_mains2).as_deref(),
            field(&form.pin_battery).as_deref(),
        )?;
        let pins =
            (pins != Pins::BREADBOARD).then(|| (pins.mains1(), pins.mains2(), pins.battery()));
        let pack = Pack::built_in(
            field(&form.pack_chemistry).as_deref(),
            field(&form.pack_cells).as_deref(),
        )?
        .map(|pack| (pack.chemistry().id().to_string(), pack.cells()));
        let given = |name: &str| {
            form.rest
                .get(&name.to_lowercase())
                .map(String::as_str)
                .filter(|v| !v.trim().is_empty())
        };
        Preset::from_vars(given)?;
        let preset: BTreeMap<String, String> = preset::VARIABLES
            .iter()
            .filter_map(|&name| Some((name.to_string(), given(name)?.to_string())))
            .collect();
        let features = features_of(form.features.as_deref(), &preset)?;
        Ok(Self {
            divider,
            mains2: form.mains2 == "1",
            pins,
            pack,
            preset,
            features,
        })
    }

    /// Kept checked, so they stay valid.
    fn pins(&self) -> Pins {
        self.pins
            .and_then(|(mains1, mains2, battery)| {
                Pins::new(mains1, mains2, battery)
                    .map_err(|e| eprintln!("stored pins: {e}"))
                    .ok()
            })
            .unwrap_or_default()
    }

    /// Kept checked, so it stays valid.
    fn pack(&self) -> Option<Pack> {
        let (chemistry, cells) = self.pack.as_ref()?;
        Pack::built_in(Some(chemistry), Some(&cells.to_string()))
            .map_err(|e| eprintln!("stored pack: {e}"))
            .ok()
            .flatten()
    }

    /// Kept checked, so it stays valid.
    fn features(&self) -> Set {
        self.features
            .as_deref()
            .and_then(|list| {
                Set::parse(list)
                    .map_err(|e| eprintln!("stored features: {e}"))
                    .ok()
            })
            .unwrap_or_else(Set::full)
    }

    fn preset(&self) -> Preset {
        Preset::from_vars(|name| self.preset.get(name).map(String::as_str)).unwrap_or_else(|e| {
            eprintln!("stored preset: {e}");
            Preset::default()
        })
    }
}

/// The features `list` names, checked with the preset's variables; `None`
/// (a form from before features) stays `None`: all of them.
fn features_of(
    list: Option<&str>,
    preset: &BTreeMap<String, String>,
) -> Result<Option<String>, String> {
    let features = list
        .map_or_else(|| Ok(Set::full()), Set::parse)
        .map_err(|e| e.to_string())?;
    for name in preset.keys() {
        features.allows(name).map_err(|e| e.to_string())?;
    }
    Ok(list.map(|_| features.list()))
}

/// The build of a device the admin added; `None` for one that registered itself.
pub(crate) fn build_of(id: &str, device: &Device, server: &Server) -> Option<Build> {
    let (secret, parts) = (
        device.secret.as_ref()?,
        device.build.clone().unwrap_or_default(),
    );
    let divider = parts.divider.and_then(|(top, bottom)| {
        Divider::built_in(Some(&top.to_string()), Some(&bottom.to_string()))
            .map_err(|e| eprintln!("stored divider: {e}"))
            .ok()
    });
    Some(Build {
        server: server.clone(),
        identity: Identity {
            id: id.to_string(),
            secret: secret.clone(),
        },
        divider,
        mains2: parts.mains2,
        pins: parts.pins(),
        pack: parts.pack(),
        preset: parts.preset(),
        features: parts.features(),
    })
}

/// The address devices call: the one this request came to (behind
/// Cloudflare, always https).
pub(crate) fn public_server(headers: &HeaderMap) -> Option<Server> {
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))?
        .to_str()
        .ok()?;
    Server::parse(&format!("https://{host}")).ok()
}

/// The build token kept in `data` (made there the first time); a fresh one
/// for a server that keeps nothing.
pub(crate) fn token(data: Option<&std::path::Path>) -> String {
    let Some(dir) = data else {
        return random_hex(24);
    };
    let path = dir.join("build-token");
    if let Some(token) = std::fs::read_to_string(&path)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| t.len() >= 32)
    {
        return token;
    }
    let token = random_hex(24);
    if let Err(error) = std::fs::write(&path, &token) {
        eprintln!("saving the build token: {error}");
    }
    token
}

/// The build token, for the admin to give a build script.
async fn show_token(State(app): State<App>, headers: HeaderMap) -> Response {
    if !app.is_admin(&headers) {
        return crate::admin::login_first();
    }
    Json(serde_json::json!({ "token": app.0.build_token })).into_response()
}

/// The call carries the build token (`Authorization: Bearer …`): a build script.
pub(crate) fn has_build_token(app: &App, headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|token| same(&app.0.build_token, token))
}

/// The admin, or a build script with the build token, adds a device: it
/// gets a new id and secret, and is waited for.
async fn add(State(app): State<App>, headers: HeaderMap, Form(form): Form<AddForm>) -> Response {
    if !app.is_admin(&headers) && !has_build_token(&app, &headers) {
        return crate::admin::login_first();
    }
    let parts = match Parts::from_form(&form) {
        Ok(parts) => parts,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response()
        }
    };
    let id = random_hex(8);
    let device = Device {
        label: crate::label::clean(&form.label, crate::label::LABEL_MAX),
        note: crate::label::clean(&form.note, crate::label::NOTE_MAX),
        secret: Some(random_hex(16)),
        build: Some(parts),
        // Its owner is about to switch it on.
        waiting: true,
        ..Device::default()
    };
    app.0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.clone(), device);
    app.save();
    Json(serde_json::json!({ "id": id })).into_response()
}

/// The admin, or a build script with the build token, changes what an added
/// device is built with; its identity stays. The next image built for it carries the change.
async fn change(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<AddForm>,
) -> Response {
    if !app.is_admin(&headers) && !has_build_token(&app, &headers) {
        return crate::admin::login_first();
    }
    let parts = match Parts::from_form(&form) {
        Ok(parts) => parts,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response()
        }
    };
    match app
        .0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&id)
        .filter(|device| device.secret.is_some())
    {
        Some(device) => device.build = Some(parts),
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Немає такого доданого пристрою" })),
            )
                .into_response()
        }
    }
    app.save();
    Json(serde_json::json!({ "id": id })).into_response()
}

/// A device's build as `NAME=value` lines, for `flash.sh --device`.
async fn env_file(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !has_build_token(&app, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(server) = public_server(&headers) else {
        return (
            StatusCode::BAD_REQUEST,
            "no Host to build the server address from\n",
        )
            .into_response();
    };
    let build = app
        .0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .and_then(|device| build_of(&id, device, &server));
    match build {
        Some(build) => {
            let lines: String = build
                .env()
                .into_iter()
                .map(|(name, value)| format!("{name}={value}\n"))
                .collect();
            (
                [
                    (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                lines,
            )
                .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            "no such device, or it registered itself (no build)\n",
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(top: &str, bottom: &str, mains2: &str) -> AddForm {
        AddForm {
            divider_top_ohm: top.into(),
            divider_bottom_ohm: bottom.into(),
            mains2: mains2.into(),
            ..AddForm::default()
        }
    }

    #[test]
    fn parts_take_both_divider_fields_or_neither() {
        assert_eq!(
            Parts::from_form(&form("", "", "")),
            Ok(Parts {
                divider: None,
                mains2: false,
                pins: None,
                pack: None,
                preset: BTreeMap::new(),
                features: None
            })
        );
        assert_eq!(
            Parts::from_form(&form(" 268600 ", "10000", "1")),
            Ok(Parts {
                divider: Some((268_600, 10_000)),
                mains2: true,
                pins: None,
                pack: None,
                preset: BTreeMap::new(),
                features: None
            })
        );
        assert!(Parts::from_form(&form("268600", "", "")).is_err());
        assert!(Parts::from_form(&form("0", "10000", "")).is_err());
    }

    #[test]
    fn a_device_has_the_features_it_was_added_with_and_an_old_one_all() {
        let parts = |features: &str, bot: &str| {
            Parts::from_form(&AddForm {
                features: Some(features.into()),
                rest: HashMap::from([
                    ("bot_token".to_string(), bot.to_string()),
                    (
                        "bot_chat_id".to_string(),
                        if bot.is_empty() { "" } else { "5" }.to_string(),
                    ),
                ]),
                ..AddForm::default()
            })
        };
        let server = Server::parse("https://iot.example.com").unwrap();
        let device = |build: Parts| Device {
            secret: Some("a".repeat(32)),
            build: Some(build),
            ..Device::default()
        };
        let mqtt = parts(" mqtt ", "").unwrap();
        let build = build_of("0123456789abcdef", &device(mqtt), &server).unwrap();
        assert_eq!(build.features.list(), "mqtt");
        let old = build_of("0123456789abcdef", &device(Parts::default()), &server).unwrap();
        assert_eq!(old.features, Set::full());
        assert!(parts("telegram,bms-jk", "").is_ok());
        assert!(parts("nope", "").is_err());
        assert!(
            parts("mqtt", "123456789:AAHabcdefghijklmnopqrstuvwxyz0123").is_err(),
            "a bot without telegram"
        );
        assert!(parts("telegram", "123456789:AAHabcdefghijklmnopqrstuvwxyz0123").is_ok());
    }

    #[test]
    fn a_self_registered_device_has_no_build() {
        let server = Server::parse("https://iot.example.com").unwrap();
        assert_eq!(
            build_of("0123456789abcdef", &Device::default(), &server),
            None
        );
        let added = Device {
            secret: Some("a".repeat(32)),
            build: Some(Parts {
                divider: Some((268_600, 10_000)),
                mains2: true,
                pins: None,
                pack: None,
                preset: BTreeMap::new(),
                features: None,
            }),
            ..Device::default()
        };
        let build = build_of("0123456789abcdef", &added, &server).unwrap();
        assert_eq!(
            (
                build.identity.secret.len(),
                build.mains2,
                build.divider.map(|d| d.top_ohm())
            ),
            (32, true, Some(268_600))
        );
    }

    #[test]
    fn a_kept_build_token_of_32_characters_or_more_stays() {
        let dir = std::env::temp_dir().join(format!("build-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("build-token");
        for (kept, stays) in [("a".repeat(32), true), ("b".repeat(31), false)] {
            std::fs::write(&path, &kept).unwrap();
            assert_eq!(token(Some(&dir)) == kept, stays, "{}", kept.len());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
