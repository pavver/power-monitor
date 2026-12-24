//! HTTP server: the single-page UI, its JSON API, and a catch-all redirect so
//! captive-portal checks land on the page. When a password is set, every API
//! call except login needs an open session.

#[cfg(feature = "mqtt")]
mod mqtt;
mod routes;

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use autotext::template;
use embedded_svc::http::{Headers, Method};
use embedded_svc::io::{Read, Write};
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use power_core::auth::Sessions;
use power_core::form;
use power_core::portal::redirect_target;
use power_core::power::Line;
#[cfg(feature = "telegram")]
use power_core::settings::BotToken;
use serde::Serialize;

use crate::battery::Bms;
use crate::locks::held;
use crate::network::Command;
use crate::random;
#[cfg(feature = "remote")]
use crate::remote::Remote;
use crate::settings::Settings;
use crate::status::Status;
use crate::voltmeter::Voltmeter;

/// The HTTP server task's stack, in bytes.
pub const STACK: usize = 8 * 1024;

/// ui/index.html, gzipped at build time (see build.rs).
const PAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz"));
/// Cascadia Code cut down to the page's characters (see ui/make-font.py).
const FONT: &[u8] = include_bytes!("../../ui/operator-mono.woff");
/// A form: the largest is a new password typed twice, 64 characters each,
/// which the page sends as %XX, up to 12 bytes a character.
pub(super) const MAX_FORM: usize = 2048;
const MAX_SESSIONS: usize = 8;
/// Slows down password guessing: after a wrong password, attempts are
/// refused this long, without holding up the server's one task.
const FAILED_LOGIN_PAUSE_MS: u64 = 1000;

type Req<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;

/// A JSON body, optionally with a cookie to set.
pub(super) struct Answer {
    body: String,
    cookie: Option<String>,
}

/// An answer, or a message for the user shown with status 400.
pub(super) type Reply = Result<Answer, String>;

pub(super) struct Auth {
    settings: Arc<Settings>,
    sessions: Mutex<Sessions>,
    /// When the last wrong password came.
    last_failed_ms: Mutex<Option<u64>>,
}

impl Auth {
    /// Whether `req` may use the panel: no password set, a session open,
    /// or relayed by the support server, whose admin logged in there (and
    /// reaches the device even after its owner changed the password).
    fn allows<C>(&self, req: &Request<C>) -> bool
    where
        C: esp_idf_svc::http::server::Connection,
    {
        self.settings.password().is_none()
            || relayed(req)
            || held(&self.sessions).is_open(req.header("Cookie"))
    }

    /// Opens a session and returns its `Set-Cookie` value.
    fn open_session(&self) -> String {
        held(&self.sessions).open(random())
    }
}

pub fn start(
    settings: Arc<Settings>,
    status: Arc<Status>,
    network: Sender<Command>,
    bms: Bms,
    voltmeter: Voltmeter,
    #[cfg(inverter)] inverter: crate::inverter::Inverter,
    #[cfg(feature = "remote")] remote: Remote,
) -> anyhow::Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        uri_match_wildcard: true,
        // Bot setup runs TLS handshakes inside handlers.
        stack_size: STACK,
        max_uri_handlers: 48,
        // Phones open several connections at once while probing the portal.
        max_open_sockets: 7,
        ..Default::default()
    })?;
    let auth = Arc::new(Auth {
        settings: settings.clone(),
        sessions: Mutex::new(Sessions::new(MAX_SESSIONS)),
        last_failed_ms: Mutex::new(None),
    });

    assets(&mut server)?;

    let device = Arc::new(routes::Device {
        settings,
        status,
        network,
        bms,
        voltmeter,
        #[cfg(inverter)]
        inverter,
        #[cfg(feature = "remote")]
        remote,
    });
    api(&mut server, &auth, &device)?;
    #[cfg(mock_mains)]
    mock_mains(&mut server, &auth)?;

    portal_redirect(&mut server)?;
    Ok(server)
}

/// Every `/api/…` route of the panel.
fn api(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    device: &Arc<routes::Device>,
) -> anyhow::Result<()> {
    routes::setup(server, auth, device)?;
    #[cfg(feature = "telegram")]
    routes::bot(server, auth, device)?;
    routes::messages(server, auth, device)?;
    #[cfg(feature = "texts")]
    routes::texts(server, auth, device)?;
    routes::battery(server, auth, device)?;
    #[cfg(inverter)]
    routes::inverter(server, auth, device)?;
    routes::mains2(server, auth, device)?;
    #[cfg(feature = "mqtt")]
    mqtt::routes(server, auth, device)?;
    #[cfg(feature = "remote")]
    routes::remote(server, auth, device)?;
    #[cfg(feature = "remote")]
    routes::saved_wifi(server, auth, device)?;
    routes::clock(server, auth, device)?;
    routes::system(server, auth)?;
    routes::access(server, auth, device)
}

/// The page and its font, both fixed in the image.
fn assets(server: &mut EspHttpServer<'static>) -> anyhow::Result<()> {
    server.fn_handler::<anyhow::Error, _>("/", Method::Get, |req| {
        let headers = [
            ("Content-Type", "text/html; charset=utf-8"),
            ("Content-Encoding", "gzip"),
        ];
        req.into_response(200, None, &headers)?.write_all(PAGE)?;
        Ok(())
    })?;

    server.fn_handler::<anyhow::Error, _>("/operator-mono.woff", Method::Get, |req| {
        let headers = [
            ("Content-Type", "font/woff"),
            ("Cache-Control", "public, max-age=31536000, immutable"),
        ];
        req.into_response(200, None, &headers)?.write_all(FONT)?;
        Ok(())
    })?;
    Ok(())
}

/// The connectivity probes phones send (generate_204, hotspot-detect.html,
/// …) and any other page: sent to the panel, so the setup network shows it.
fn portal_redirect(server: &mut EspHttpServer<'static>) -> anyhow::Result<()> {
    server.fn_handler::<anyhow::Error, _>("/*", Method::Get, |req| {
        let location = redirect_target(req.header("Host"));
        req.into_response(
            302,
            None,
            &[("Location", &location), ("Cache-Control", "no-store")],
        )?;
        Ok(())
    })?;
    Ok(())
}

/// A mains switch for builds without optocouplers (`mock_mains`).
#[cfg(mock_mains)]
fn mock_mains(server: &mut EspHttpServer<'static>, auth: &Arc<Auth>) -> anyhow::Result<()> {
    post(server, auth, "/api/mock/mains", |body| {
        let (index, present) = mock_switch(body.trim())?;
        crate::sensor::mock::PRESENT[index].store(present, std::sync::atomic::Ordering::Relaxed);
        json(&body.trim())
    })
}

/// "on", "off" for input 1; "mains2=on", "mains2=off" for input 2.
#[cfg(mock_mains)]
fn mock_switch(body: &str) -> Result<(usize, bool), String> {
    let (line, state) = body.split_once('=').unwrap_or(("mains1", body));
    let present = match state {
        "on" => true,
        "off" => false,
        _ => return Err("on або off".into()),
    };
    match line {
        "mains1" => Ok((0, present)),
        "mains2" => Ok((1, present)),
        _ => Err("mains1 або mains2".into()),
    }
}

fn login(auth: &Auth, body: &str) -> Reply {
    let attempt = form::field(&form::parse(body), "password").to_string();
    let now = crate::status::now_ms();
    let mut last_failed = held(&auth.last_failed_ms);
    if last_failed.is_some_and(|at| now.saturating_sub(at) < FAILED_LOGIN_PAUSE_MS) {
        return Err("Забагато спроб, спробуйте за секунду.".to_string());
    }
    match auth.settings.password() {
        Some(hash) if !hash.verify(&attempt) => {
            *last_failed = Some(now);
            Err("Невірний пароль.".to_string())
        }
        _ => Ok(Answer {
            body: json_text(&"ok"),
            cookie: Some(auth.open_session()),
        }),
    }
}

#[cfg(feature = "telegram")]
fn token(body: &str) -> Result<BotToken, String> {
    BotToken::parse(form::field(&form::parse(body), "token")).map_err(|e| e.to_string())
}

/// `value` as JSON. Our types always serialize; should one not, the log
/// names the cause and the page gets an empty answer it reports as failed.
fn json_text<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|error| {
        log::error!("web: an answer did not serialize: {error}");
        String::new()
    })
}

fn json<T: Serialize + ?Sized>(value: &T) -> Reply {
    plain(json_text(value))
}

fn plain(body: String) -> Reply {
    Ok(Answer { body, cookie: None })
}

/// A route's own work. Boxed, so that the wrapper around it (password
/// check, body, answer) is compiled once, not once per route.
type Handler = Box<dyn Fn(&str, &str) -> Reply + Send + Sync>;

fn get<F>(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    handler: F,
) -> anyhow::Result<()>
where
    F: Fn() -> Reply + Send + Sync + 'static,
{
    serve_get(server, auth, uri, Box::new(move |_, _| handler()))
}

/// Whether the support server's relay sent `req` (power_core::relay_key).
#[cfg(feature = "remote")]
fn relayed<C: esp_idf_svc::http::server::Connection>(req: &Request<C>) -> bool {
    crate::remote::relay_key().admits(req.header(power_core::relay_key::HEADER))
}

#[cfg(not(feature = "remote"))]
fn relayed<C: esp_idf_svc::http::server::Connection>(_: &Request<C>) -> bool {
    false
}

/// A change asked by a page on another site (power_core::auth::same_origin);
/// the relay's requests carry its key instead.
fn foreign<C: esp_idf_svc::http::server::Connection>(req: &Request<C>) -> bool {
    !relayed(req) && !power_core::auth::same_origin(req.header("Origin"), req.header("Host"))
}

const FOREIGN: &str = "Запит не зі сторінки пристрою: відхилено.";

/// Like `get`, answered only to the support server's relay: what a phone
/// on the open setup network must not read.
#[cfg(feature = "remote")]
fn get_relayed<F>(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    handler: F,
) -> anyhow::Result<()>
where
    F: Fn() -> Reply + Send + Sync + 'static,
{
    let auth = auth.clone();
    server.fn_handler::<anyhow::Error, _>(uri, Method::Get, move |req| {
        if !auth.allows(&req) {
            return deny(req);
        }
        if !relayed(&req) {
            return respond(req, Err("Видно лише через віддалену підтримку.".into()));
        }
        respond(req, handler())
    })?;
    Ok(())
}

fn serve_get(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    handler: Handler,
) -> anyhow::Result<()> {
    let auth = auth.clone();
    server.fn_handler::<anyhow::Error, _>(uri, Method::Get, move |req| {
        if !auth.allows(&req) {
            return deny(req);
        }
        respond(req, handler("", ""))
    })?;
    Ok(())
}

fn post<F>(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    handler: F,
) -> anyhow::Result<()>
where
    F: Fn(&str) -> Reply + Send + Sync + 'static,
{
    accept(
        server,
        auth,
        uri,
        MAX_FORM,
        Box::new(move |_, body| handler(body)),
    )
}

/// Like `post`, for a body that is plain text: the handler also gets the
/// query string that names what the text is for.
/// The text is a message text, so it is held to `template::MAX_BYTES`.
fn post_text<F>(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    handler: F,
) -> anyhow::Result<()>
where
    F: Fn(&str, &str) -> Reply + Send + Sync + 'static,
{
    accept(server, auth, uri, template::MAX_BYTES, Box::new(handler))
}

pub(super) fn accept(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    limit: usize,
    handler: Handler,
) -> anyhow::Result<()> {
    accept_seeing(server, auth, uri, limit, move |query, body, _| {
        handler(query, body)
    })
}

/// Like `accept`; the handler also hears whether the support server's
/// relay sent the request.
pub(super) fn accept_seeing(
    server: &mut EspHttpServer<'static>,
    auth: &Arc<Auth>,
    uri: &str,
    limit: usize,
    handler: impl Fn(&str, &str, bool) -> Reply + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let auth = auth.clone();
    server.fn_handler::<anyhow::Error, _>(uri, Method::Post, move |mut req| {
        if foreign(&req) {
            return respond(req, Err(FOREIGN.into()));
        }
        if !auth.allows(&req) {
            return deny(req);
        }
        let query = req
            .uri()
            .split_once('?')
            .map_or("", |(_, query)| query)
            .to_string();
        let via_relay = relayed(&req);
        let reply = read_body(&mut req, limit).and_then(|body| handler(&query, &body, via_relay));
        respond(req, reply)
    })?;
    Ok(())
}

/// 401 with a flag the page uses to show the login screen.
fn deny(req: Req) -> anyhow::Result<()> {
    let body = serde_json::json!({ "error": "Потрібен пароль.", "login": true }).to_string();
    let headers = [
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
    ];
    req.into_response(401, None, &headers)?
        .write_all(body.as_bytes())?;
    Ok(())
}

fn respond(req: Req, reply: Reply) -> anyhow::Result<()> {
    let (code, answer) = match reply {
        Ok(answer) => (200, answer),
        Err(message) => (
            400,
            Answer {
                body: serde_json::json!({ "error": message }).to_string(),
                cookie: None,
            },
        ),
    };
    let mut headers = vec![
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
    ];
    if let Some(cookie) = &answer.cookie {
        headers.push(("Set-Cookie", cookie));
    }
    req.into_response(code, None, &headers)?
        .write_all(answer.body.as_bytes())?;
    Ok(())
}

fn read_body(req: &mut Req, limit: usize) -> Result<String, String> {
    let len = req.content_len().unwrap_or(0) as usize;
    if len > limit {
        return Err("Запит завеликий.".to_string());
    }
    let mut body = vec![0; len];
    req.read_exact(&mut body).map_err(|e| format!("{e:?}"))?;
    Ok(String::from_utf8(body)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// A restart asked for, by the owner or by the device itself: the next
/// start goes on from the power states seen now instead of announcing
/// itself in Telegram.
pub(crate) fn planned_restart(settings: &Settings, status: &Status) {
    for line in [Line::Mains, Line::Mains2] {
        let Some(state) = status.power(line) else {
            continue;
        };
        if let Err(error) = settings.keep_power_for_restart(line, state) {
            log::error!("keeping the {} state for the restart: {error}", line.name());
        }
    }
    restart_soon();
}

/// Lets the response reach the browser before the reboot; short of memory
/// for that, restarts now.
fn restart_soon() {
    let spawned = thread::Builder::new().spawn(|| {
        thread::sleep(Duration::from_secs(2));
        esp_idf_svc::hal::reset::restart();
    });
    if let Err(error) = spawned {
        log::error!("restart thread: {error}");
        esp_idf_svc::hal::reset::restart();
    }
}
