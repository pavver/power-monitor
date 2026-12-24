//! Remote support server. Power monitors check in here; in a session they
//! long-poll for requests to their panel, and the owner's browser reaches a
//! device's panel through this relay. Meant to run behind Cloudflare Tunnel,
//! which provides HTTPS; nothing here listens on a public port by itself.
//!
//! Device calls (`/device/…`) carry `x-device-id` and `x-device-secret`. A
//! device is added by the admin, who gets its build (`build`): the server
//! makes its id and secret, and the firmware is built with them. Devices
//! from before that registered themselves; they keep working, known by a
//! hash of their secret. Unknown devices are refused. Everything else needs
//! the admin cookie (or the build token: `/build/…`, adding a device and changing
//! its build). Any other path
//! goes to the device picked with "Відкрити панель".

mod admin;
mod assets;
pub mod bans;
mod build;
pub mod captcha;
mod device;
mod features;
mod journal;
mod label;
pub mod relay;
pub mod sessions;
mod update;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::http::{header, HeaderMap, StatusCode};
use axum::Router;
use power_core::remote;
use relay::relay;
pub use relay::Link;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How long a long poll is held; well under Cloudflare's 100 s limit.
pub const POLL: Duration = Duration::from_secs(25);
/// How long a browser request waits for the device to take it. A device that
/// stopped polling (it is busy, e.g. scanning for a BMS, or gone) fails the
/// request fast instead of holding the page until Cloudflare cuts it.
pub const PICKUP: Duration = Duration::from_secs(15);
/// How long the browser waits for the device's answer once it took the
/// request (a firmware upload is the slowest).
pub const ANSWER: Duration = Duration::from_secs(95);
/// A device that polled this recently is in a session.
pub const ONLINE: Duration = Duration::from_secs(40);
pub(crate) const ADMIN_COOKIE: &str = "svitlo_admin";
/// The admin's logins (see `sessions`), in the data directory.
const SESSIONS_FILE: &str = "admin-sessions.json";
pub const DEVICE_COOKIE: &str = "svitlo_device";

pub struct Config {
    pub admin_password: String,
    /// Where devices.json (and the build token) live; `None` keeps
    /// everything in memory (tests).
    pub data: Option<PathBuf>,
    /// What the login's proof of work asks of a browser.
    pub login_work: captcha::Work,
}

/// What is remembered about a device.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Device {
    /// What the device calls itself (its own settings); it says so at each check-in.
    name: String,
    /// What the admin calls it; only here, never sent to the device.
    #[serde(default)]
    label: String,
    /// The admin's note on it; only here too.
    #[serde(default)]
    note: String,
    version: String,
    /// Its setup network's name, as it last said (power_core::name).
    #[serde(default)]
    setup: String,
    /// Of a self-registered device (the old way); empty for one added by the admin.
    secret_hash: String,
    /// Of a device added by the admin: built into its firmware, kept so the
    /// next build carries it too.
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    build: Option<build::Parts>,
    /// Unix seconds of the last call.
    last_seen: u64,
    /// The owner waits for it: it should check in often.
    waiting: bool,
    /// Open a session at the next check-in.
    want_session: bool,
    #[serde(default)]
    pending_secret_hash: Option<String>,
    #[serde(default)]
    pending_since: u64,
    /// What its check-ins said (`journal`).
    #[serde(default)]
    notes: Vec<journal::Note>,
}

struct Inner {
    config: Config,
    devices: Mutex<HashMap<String, Device>>,
    links: Mutex<HashMap<String, Arc<Link>>>,
    admins: Mutex<sessions::Sessions>,
    captchas: Mutex<captcha::Gate>,
    bans: Mutex<bans::Bans>,
    /// Lets a build script fetch a device's build (`/build/{id}`).
    build_token: String,
    /// The admin login of the agents' door (`agent_router`): made at each
    /// start, kept only in memory, never sent anywhere.
    agent_token: String,
}

#[derive(Clone)]
pub struct App(Arc<Inner>);

impl App {
    /// The server on `config`'s data. A devices file it cannot read is an
    /// error: starting without it would save an empty list over it.
    pub fn new(config: Config) -> Result<Self, String> {
        let devices = load(config.data.as_deref(), "devices.json")?;
        let build_token = build::token(config.data.as_deref());
        // Lost logins only ask the admin to log in again.
        let admins = load(config.data.as_deref(), SESSIONS_FILE).unwrap_or_else(|error| {
            eprintln!("{error}; the admin logs in again");
            sessions::Sessions::default()
        });
        let captchas = captcha::Gate::new(config.login_work, &mut rand::rng());
        Ok(Self(Arc::new(Inner {
            build_token,
            agent_token: random_hex(16),
            config,
            devices: Mutex::new(devices),
            links: Mutex::default(),
            admins: Mutex::new(admins),
            captchas: Mutex::new(captchas),
            bans: Mutex::default(),
        })))
    }

    pub fn router(self) -> Router {
        journal::routes(update::routes(label::routes(features::routes(
            build::routes(admin::routes(device::routes(assets::routes(Router::new())))),
        ))))
        .fallback(relay)
        .with_state(self)
    }

    /// The agents' door: the whole server, every request logged in as the
    /// admin. Serve it only where nothing but this machine reaches it.
    /// `public` is the address devices call (`https://…`): the door's own
    /// is no address for a device, so without it the door shows no builds.
    pub fn agent_router(self, public: Option<String>) -> Router {
        let login = format!("{ADMIN_COOKIE}={}", self.0.agent_token);
        let host = public
            .as_deref()
            .map(|server| server.trim_start_matches("https://").trim_end_matches('/'))
            .unwrap_or_default()
            .parse::<header::HeaderValue>()
            .unwrap_or_else(|_| header::HeaderValue::from_static(""));
        self.router().layer(axum::middleware::map_request(
            move |mut request: axum::extract::Request| {
                let login = login.clone();
                request
                    .headers_mut()
                    .insert("x-forwarded-host", host.clone());
                async move { logged_in(request, &login) }
            },
        ))
    }

    pub(crate) fn link(&self, id: &str) -> Arc<Link> {
        self.0
            .links
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(Link::new()))
            .clone()
    }

    /// Changes the device `id` and saves the devices; `false` when there is
    /// no such device.
    pub(crate) fn edit_device(&self, id: &str, change: impl FnOnce(&mut Device)) -> bool {
        let mut devices = self
            .0
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(device) = devices.get_mut(id) else {
            return false;
        };
        change(device);
        drop(devices);
        self.save();
        true
    }

    fn save(&self) {
        let Some(dir) = &self.0.config.data else {
            return;
        };
        let saving = SAVING.lock().unwrap_or_else(PoisonError::into_inner);
        let devices = self
            .0
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let json = serde_json::to_vec_pretty(&*devices);
        drop(devices);
        store(dir, "devices.json", "devices", json);
        drop(saving);
    }

    /// The device making this call; only a known one.
    fn device(&self, headers: &HeaderMap) -> Result<String, StatusCode> {
        let field = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
        };
        let identity = format!(
            "id={}&secret={}",
            field("x-device-id"),
            field("x-device-secret")
        );
        let identity = remote::Identity::from_form(&identity).ok_or(StatusCode::FORBIDDEN)?;
        let mut devices = self
            .0
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let device = devices.get_mut(&identity.id).ok_or(StatusCode::FORBIDDEN)?;
        let check = match &device.secret {
            Some(secret) if same(secret, &identity.secret) => Check::Known,
            Some(_) => Check::Refused,
            None => self_registered(device, &identity.secret),
        };
        match check {
            Check::Known => {
                device.last_seen = unix_now();
                Ok(identity.id)
            }
            Check::Refused => Err(StatusCode::FORBIDDEN),
            Check::NewKey => {
                drop(devices);
                self.save();
                Err(StatusCode::FORBIDDEN)
            }
        }
    }

    pub(crate) fn is_admin(&self, headers: &HeaderMap) -> bool {
        let Some(token) = cookie(headers, ADMIN_COOKIE) else {
            return false;
        };
        if same(token, &self.0.agent_token) {
            return true;
        }
        let checked = self
            .0
            .admins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check(&sha256(token), unix_now());
        if checked.changed {
            self.save_sessions();
        }
        checked.valid
    }

    /// A new login: its token for the cookie.
    pub(crate) fn open_admin_session(&self) -> String {
        let token = random_hex(16);
        self.0
            .admins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open(sha256(&token), unix_now());
        self.save_sessions();
        token
    }

    fn save_sessions(&self) {
        let Some(dir) = &self.0.config.data else {
            return;
        };
        let saving = SAVING.lock().unwrap_or_else(PoisonError::into_inner);
        let admins = self.0.admins.lock().unwrap_or_else(PoisonError::into_inner);
        let json = serde_json::to_vec(&*admins);
        drop(admins);
        store(dir, SESSIONS_FILE, "admin sessions", json);
        drop(saving);
    }
}

enum Check {
    Known,
    Refused,
    /// Refused, and a new secret is kept for the admin: worth saving.
    NewKey,
}

/// A device from before the admin added devices, known by the hash of the
/// secret it made itself. Reflashed, wiped, or someone else: a new secret is
/// kept for the admin to decide on (the board keeps retrying).
fn self_registered(device: &mut Device, secret: &str) -> Check {
    let hash = sha256(secret);
    if same(&device.secret_hash, &hash) {
        return Check::Known;
    }
    if device.pending_secret_hash.as_deref() == Some(hash.as_str()) {
        return Check::Refused;
    }
    device.pending_secret_hash = Some(hash);
    device.pending_since = unix_now();
    Check::NewKey
}

/// The JSON file `name` of the data folder; nothing yet (no folder, no
/// file) is the empty value.
fn load<T: serde::de::DeserializeOwned + Default>(
    dir: Option<&Path>,
    name: &str,
) -> Result<T, String> {
    let Some(dir) = dir else {
        return Ok(T::default());
    };
    let path = dir.join(name);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Held from a snapshot to its file in place: two saves at once on the
/// runtime's threads would share one temporary file (a torn file, which
/// stops the next start) or rename an older snapshot over a newer one.
static SAVING: Mutex<()> = Mutex::new(());

/// Writes `json` to `name` in `dir` through a temporary file, so a crash
/// halfway never leaves a torn file. A failure, of `json` too, is logged
/// as saving `what`, and the last good file stays: never an empty one.
/// The caller holds `SAVING`.
fn store(dir: &Path, name: &str, what: &str, json: serde_json::Result<Vec<u8>>) {
    let json = match json {
        Ok(json) => json,
        Err(error) => return eprintln!("saving {what}: {error}"),
    };
    let temp = dir.join(format!("{name}.tmp"));
    let written = std::fs::File::create(&temp).and_then(|mut file| {
        std::io::Write::write_all(&mut file, &json)?;
        // On disk before the rename: a power cut leaves the old or the new.
        file.sync_all()
    });
    if let Err(error) = written.and_then(|()| std::fs::rename(&temp, dir.join(name))) {
        eprintln!("saving {what}: {error}");
    }
}

pub(crate) fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Equal without telling how much matched.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn random_hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}

pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// `request` with the agents' admin login among its cookies, in place of any
/// it brought.
fn logged_in(mut request: axum::extract::Request, login: &str) -> axum::extract::Request {
    let theirs = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && !pair.starts_with(&format!("{ADMIN_COOKIE}=")))
        .collect::<Vec<_>>();
    let cookies = std::iter::once(login)
        .chain(theirs)
        .collect::<Vec<_>>()
        .join("; ");
    if let Ok(value) = cookies.parse() {
        request.headers_mut().insert(header::COOKIE, value);
    }
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_tells_only_equal_strings() {
        assert!(same("ab", "ab"));
        assert!(!same("ab", "ba"), "differences must not cancel out");
        assert!(!same("ab", "abc"));
    }
}
