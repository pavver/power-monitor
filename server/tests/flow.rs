//! The server driven through its router: a fake device on one side, the
//! owner's browser on the other.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, Request, StatusCode};
use remote_server::{App, Config};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const ID: &str = "0123456789abcdef";
const SECRET: &str = "00112233445566778899aabbccddeeff";

fn config(data: PathBuf) -> Config {
    Config {
        admin_password: "correct horse battery".into(),
        data: Some(data),
        login_work: remote_server::captcha::Work::TRIVIAL,
    }
}

/// The token build scripts use, as the admin page shows it.
async fn build_token(app: &App, cookies: &str) -> String {
    let (status, _, body) = call(app, browser("GET", "/admin/api/build-token", cookies, "")).await;
    assert_eq!(status, StatusCode::OK);
    json(&body)["token"].as_str().unwrap().to_string()
}

/// A request as it reaches the server through the tunnel.
fn from_outside(request: Request<Body>) -> Request<Body> {
    let (mut parts, body) = request.into_parts();
    parts
        .headers
        .insert(header::HOST, "iot.example.com".parse().unwrap());
    Request::from_parts(parts, body)
}

/// A data folder of its own, where the server already knows the test
/// device the old way: it registered itself, so only its secret's hash is
/// kept. Devices from before the admin added them still work like this.
fn data_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "flow-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let hash: String = Sha256::digest(SECRET.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let devices = serde_json::json!({ ID: { "name": "", "version": "", "secret_hash": hash, "last_seen": 0, "waiting": false, "want_session": false } });
    std::fs::write(dir.join("devices.json"), devices.to_string()).unwrap();
    dir
}

fn app() -> App {
    App::new(config(data_dir())).unwrap()
}

async fn call(app: &App, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = app.clone().router().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    (
        parts.status,
        parts.headers,
        to_bytes(body, usize::MAX).await.unwrap().to_vec(),
    )
}

fn device(method: &str, uri: &str, secret: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-device-id", ID)
        .header("x-device-secret", secret)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body.into())
        .unwrap()
}

async fn checkin(app: &App) -> Value {
    let (status, _, body) = call(
        app,
        device(
            "POST",
            "/device/checkin",
            SECRET,
            "name=%D0%94%D1%96%D0%BC&version=0.1.0",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&body).unwrap()
}

fn login(form: &str) -> Request<Body> {
    Request::post("/admin/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form.to_string()))
        .unwrap()
}

/// A solved login challenge, as the widget sends it, ready for a form.
async fn captcha(app: &App) -> String {
    let (_, _, body) = call(
        app,
        Request::get("/admin/api/captcha")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let challenge = serde_json::from_slice(&body).unwrap();
    remote_server::captcha::solve(&challenge)
        .unwrap()
        .replace('+', "%2B")
        .replace('/', "%2F")
        .replace('=', "%3D")
}

/// Logs in and returns the cookie header for a browser that picked the device.
async fn admin(app: &App) -> String {
    let solved = captcha(app).await;
    let (_, headers, _) = call(
        app,
        login(&format!("password=correct+horse+battery&altcha={solved}")),
    )
    .await;
    let set = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    let token = set.split(';').next().unwrap().to_string();
    format!("{token}; svitlo_device={ID}; session=panel-token")
}

fn json(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap()
}

fn browser(method: &str, uri: &str, cookies: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookies)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body.into())
        .unwrap()
}

#[tokio::test]
async fn a_known_device_checks_in_and_its_secret_must_match() {
    let app = app();
    assert_eq!(
        checkin(&app).await,
        serde_json::json!({ "session": false, "soon": false })
    );
    let (status, _, _) = call(&app, device("POST", "/device/checkin", &"f".repeat(32), "")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = call(&app, device("POST", "/device/checkin", "short", "")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_started_device_is_waited_for() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let (status, _, body) = call(
        &app,
        device(
            "POST",
            "/device/checkin",
            SECRET,
            "name=x&version=0.1.0&start=1",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        serde_json::json!({ "session": false, "soon": true })
    );
    // The switch shows it, and the next plain check-in keeps it on.
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(json(&body)[0]["waiting"], true);
    assert_eq!(checkin(&app).await["soon"], true);
}

#[tokio::test]
async fn the_admin_sees_the_setup_network_and_its_default_password() {
    let app = app();
    let cookies = admin(&app).await;
    checkin(&app).await;
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(
        json(&body)[0]["setup"],
        Value::Null,
        "firmware from before says none"
    );
    let said = "version=0.1.0&setup=pm_5A3C91";
    call(&app, device("POST", "/device/checkin", SECRET, said)).await;
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(
        json(&body)[0]["setup"],
        serde_json::json!({ "ssid": "pm_5A3C91", "password": "55555555" })
    );
}

#[tokio::test]
async fn the_notes_of_check_ins_make_the_device_journal() {
    let app = app();
    let cookies = admin(&app).await;
    let checkin_with = |body: &'static str| {
        let app = app.clone();
        async move {
            call(&app, device("POST", "/device/checkin", SECRET, body))
                .await
                .0
        }
    };
    let started = "version=0.1.0&start=1&note=%D0%B7%D0%B0%D0%BF%D1%83%D1%81%D0%BA%3A+PowerOn";
    let again = "version=0.1.0&note=%D0%B7%D0%B0%D0%BF%D1%83%D1%81%D0%BA%3A+PowerOn";
    assert_eq!(checkin_with(started).await, StatusCode::OK);
    assert_eq!(checkin_with(again).await, StatusCode::OK);
    // Firmware from before notes: nothing changes.
    assert_eq!(checkin_with("version=0.1.0").await, StatusCode::OK);
    assert_eq!(
        checkin_with("version=0.1.0&note=crash%0A%07x").await,
        StatusCode::OK
    );
    let uri = format!("/admin/api/devices/{ID}/journal");
    let (status, _, body) = call(&app, browser("GET", &uri, &cookies, "")).await;
    assert_eq!(status, StatusCode::OK);
    let journal = json(&body);
    let texts: Vec<&str> = journal
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().unwrap())
        .collect();
    // Newest first; control characters other than line breaks dropped.
    assert_eq!(texts, ["crash\nx", "запуск: PowerOn"]);
    let (status, _, _) = call(&app, browser("GET", &uri, "", "")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// Paused time: the long poll below runs out without waiting 25 real seconds.
#[tokio::test(start_paused = true)]
async fn waiting_flag_brings_the_device_back_soon_and_open_asks_for_a_session() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/waiting"),
            &cookies,
            "on=1",
        ),
    )
    .await;
    assert_eq!(
        checkin(&app).await,
        serde_json::json!({ "session": false, "soon": true })
    );

    let (status, headers, body) = call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json(&body), serde_json::json!({ "online": false }));
    assert!(headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .starts_with(&format!("svitlo_device={ID};")));
    assert_eq!(checkin(&app).await["session"], true);

    // Once the session starts the request is used up.
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(checkin(&app).await["session"], false);
}

#[tokio::test]
async fn browser_requests_reach_the_panel_and_come_back() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    let device_side = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let (_, _, body) = call(
                &app,
                device("GET", &format!("/device/body/{rid}"), SECRET, ""),
            )
            .await;
            // Binary answers survive, blank lines inside included.
            let mut reply =
                b"content-type: application/octet-stream\nset-cookie: session=new; Path=/\n\n"
                    .to_vec();
            reply.extend_from_slice(&[0, 10, 10, 255]);
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "201".parse().unwrap());
            call(&app, request).await;
            (job, body)
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, headers, body) = call(
        &app,
        browser("POST", "/api/messages?x=1", &cookies, "device_name=a"),
    )
    .await;
    let (job, relayed_body) = device_side.await.unwrap();
    assert_eq!(job["method"], "POST");
    assert_eq!(job["path"], "/api/messages?x=1");
    assert_eq!(
        job["cookie"],
        Value::Null,
        "browser cookies are ignored, server has no panel session yet"
    );
    assert_eq!(job["content_type"], "application/x-www-form-urlencoded");
    assert_eq!(job["body_len"], 13);
    assert_eq!(relayed_body, b"device_name=a");
    assert_eq!(status, StatusCode::CREATED);
    assert!(
        headers.get(header::SET_COOKIE).is_none(),
        "panel Set-Cookie never reaches the browser"
    );
    assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(body, [0, 10, 10, 255]);

    // Next request carries the stored session token
    let device_side2 = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let reply = b"content-type: text/plain\n\nok".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
            job
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, _, _) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(status, StatusCode::OK);
    let job2 = device_side2.await.unwrap();
    assert_eq!(job2["cookie"], "session=new");
}

#[tokio::test]
async fn the_relay_needs_the_admin() {
    let app = app();
    checkin(&app).await;
    let (status, headers, _) = call(
        &app,
        browser("GET", "/api/state", &format!("svitlo_device={ID}"), ""),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/admin");
    let solved = captcha(&app).await;
    let (status, headers, body) =
        call(&app, login(&format!("password=guess&altcha={solved}"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(headers.get(header::SET_COOKIE).is_none());
    assert_eq!(json(&body)["field"], "password");
}

// Paused time: failed logins wait a second.
#[tokio::test(start_paused = true)]
async fn the_password_alone_does_not_log_in() {
    let app = app();
    for form in [
        "password=correct+horse+battery",
        "password=correct+horse+battery&altcha=e30%3D",
    ] {
        let (status, headers, body) = call(&app, login(form)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(headers.get(header::SET_COOKIE).is_none());
        assert_eq!(json(&body)["field"], "captcha");
    }
    // A wrong password uses the solution up, a second later.
    let solved = captcha(&app).await;
    let started = tokio::time::Instant::now();
    call(&app, login(&format!("password=guess&altcha={solved}"))).await;
    assert!(started.elapsed() >= Duration::from_secs(1));
    let (_, headers, _) = call(
        &app,
        login(&format!("password=correct+horse+battery&altcha={solved}")),
    )
    .await;
    assert!(headers.get(header::SET_COOKIE).is_none());
}

/// A login from `ip` as Cloudflare passes it on.
fn login_from(ip: &str, form: &str) -> Request<Body> {
    let mut request = login(form);
    request
        .headers_mut()
        .insert("cf-connecting-ip", ip.parse().unwrap());
    request
}

#[tokio::test(start_paused = true)]
async fn three_failures_shadow_ban_the_address_whatever_the_password() {
    let app = app();
    let (guesser, admin) = ("203.0.113.7", "198.51.100.1");
    for _ in 0..3 {
        let form = format!("password=guess&altcha={}", captcha(&app).await);
        assert_eq!(
            call(&app, login_from(guesser, &form)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let right = format!(
        "password=correct+horse+battery&altcha={}",
        captcha(&app).await
    );
    let (status, headers, body) = call(&app, login_from(guesser, &right)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(headers.get(header::SET_COOKIE).is_none());
    assert_eq!(
        (json(&body)["field"].as_str(), json(&body)["error"].as_str()),
        (Some("password"), Some("Невірний пароль."))
    );
    // An unsolved challenge reads as it always does: nothing tells the ban.
    let (_, _, body) = call(&app, login_from(guesser, "password=correct+horse+battery")).await;
    assert_eq!(json(&body)["field"], "captcha");

    let right = format!(
        "password=correct+horse+battery&altcha={}",
        captcha(&app).await
    );
    let (status, headers, _) = call(&app, login_from(admin, &right)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::SET_COOKIE).is_some());
}

#[tokio::test(start_paused = true)]
async fn a_solved_captcha_logs_in_once() {
    let app = app();
    let form = format!(
        "password=correct+horse+battery&altcha={}",
        captcha(&app).await
    );
    let (status, headers, _) = call(&app, login(&form)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::SET_COOKIE).is_some());
    let (_, headers, _) = call(&app, login(&form)).await;
    assert!(headers.get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn the_challenge_is_signed_fresh_each_time_for_the_widget() {
    let app = app();
    let fetch = || async {
        let (status, headers, body) = call(
            &app,
            Request::get("/admin/api/captcha")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            (status, &headers[header::CACHE_CONTROL]),
            (
                StatusCode::OK,
                &"no-store".parse::<header::HeaderValue>().unwrap()
            )
        );
        json(&body)
    };
    let (one, two) = (fetch().await, fetch().await);
    assert_eq!(one["parameters"]["algorithm"], "PBKDF2/SHA-256");
    assert!(one["signature"].is_string() && one["parameters"]["expiresAt"].is_i64());
    assert_ne!(one["parameters"]["nonce"], two["parameters"]["nonce"]);
}

#[tokio::test]
async fn a_device_out_of_session_is_asked_for_one() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let (status, headers, _) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], format!("/admin?open={ID}"));
}

#[tokio::test]
async fn ending_the_session_tells_the_device() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let waiting = {
        let app = app.clone();
        tokio::spawn(async move {
            call(&app, device("GET", "/device/next", SECRET, ""))
                .await
                .0
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    assert_eq!(waiting.await.unwrap(), StatusCode::GONE);
}

#[tokio::test]
async fn admin_and_assets_are_served_with_correct_content_types() {
    let app = app();
    let (status, headers, body) =
        call(&app, Request::get("/admin").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains("/admin/admin.js"));
    assert!(html.contains("/admin/admin_bg.wasm"));

    let (status, headers, _) =
        call(&app, Request::get("/admin/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");

    let (status, headers, js) = call(
        &app,
        Request::get("/admin/admin.js").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/javascript");
    assert!(!js.is_empty());

    let (status, headers, wasm) = call(
        &app,
        Request::get("/admin/admin_bg.wasm")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");
    assert!(wasm.starts_with(b"\0asm"));

    let (status, headers, wasm2) = call(
        &app,
        Request::get("/admin/admin.wasm")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");
    assert!(wasm2.starts_with(b"\0asm"));

    let (status, headers, css) = call(
        &app,
        Request::get("/admin/admin.css")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert!(!css.is_empty());

    let (status, headers, font) = call(
        &app,
        Request::get("/admin/assets/fonts/CascadiaCode.ttf")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "font/ttf");
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=86400");
    assert!(!font.is_empty());

    let (status, headers, ofl) = call(
        &app,
        Request::get("/admin/assets/fonts/CascadiaCode-OFL.txt")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=86400");
    assert!(!ofl.is_empty());

    for (path, cache) in [
        ("/admin", "no-store"),
        ("/admin/index.html", "no-store"),
        ("/admin/admin.js", "public, max-age=3600"),
        ("/admin/admin_bg.wasm", "public, max-age=3600"),
        ("/admin/admin.css", "public, max-age=3600"),
        ("/admin/assets/altcha/altcha.min.js", "public, max-age=3600"),
        ("/admin/assets/altcha/LICENSE.txt", "public, max-age=86400"),
    ] {
        let (status, headers, _) =
            call(&app, Request::get(path).body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], cache, "{path}");
    }
}

/// Cloudflare keeps the code files for hours: the page names each one with a
/// version of its content, so a new build is never paired with an old file.
#[tokio::test]
async fn the_page_asks_for_this_builds_code_files() {
    let app = app();
    let (_, _, page) = call(&app, Request::get("/admin").body(Body::empty()).unwrap()).await;
    let page = String::from_utf8(page).unwrap();
    for file in [
        "/admin/admin.js",
        "/admin/admin_bg.wasm",
        "/admin/admin.css",
        "/admin/assets/altcha/altcha.min.js",
    ] {
        let (_, _, body) = call(&app, Request::get(file).body(Body::empty()).unwrap()).await;
        let versioned = format!("{file}?v={:016x}", fnv1a(&body));
        assert!(
            page.contains(&format!("\"{versioned}\"")) || page.contains(&format!("'{versioned}'")),
            "{file} not versioned in {page}"
        );
        assert!(
            !page.contains(&format!("\"{file}\"")) && !page.contains(&format!("'{file}'")),
            "{file} left unversioned"
        );
        let (status, _, served) = call(
            &app,
            Request::get(versioned.as_str())
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!((status, served), (StatusCode::OK, body), "{versioned}");
    }
}

/// FNV-1a, as the server versions its files.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[tokio::test]
async fn the_device_list_needs_the_admin_and_follows_the_actions() {
    let app = app();
    checkin(&app).await;
    let (status, _, body) = call(&app, browser("GET", "/admin/api/devices", "", "")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json(&body), serde_json::json!({ "login": true }));
    let (status, _, _) = call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/waiting"), "", "on=1"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let cookies = admin(&app).await;
    let list = |app: App, cookies: String| async move {
        json(
            &call(&app, browser("GET", "/admin/api/devices", &cookies, ""))
                .await
                .2,
        )
    };
    let devices = list(app.clone(), cookies.clone()).await;
    assert_eq!(devices[0]["id"], ID);
    assert_eq!(devices[0]["name"], "Дім");
    assert_eq!(devices[0]["version"], "0.1.0");
    assert_eq!(devices[0]["online"], false);
    assert_eq!(devices[0]["requested"], false);
    assert_eq!(devices[0]["waiting"], false);

    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/waiting"),
            &cookies,
            "on=1",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    let devices = list(app.clone(), cookies.clone()).await;
    assert_eq!(devices[0]["waiting"], true);
    assert_eq!(devices[0]["requested"], true);

    let (status, _, _) = call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/forget"), &cookies, ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list(app.clone(), cookies.clone()).await,
        serde_json::json!([])
    );
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/waiting"),
            &cookies,
            "on=1",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn after_ending_the_session_the_browser_goes_back_to_the_admin_at_once() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let waiting = {
        let app = app.clone();
        tokio::spawn(async move { call(&app, device("GET", "/device/next", SECRET, "")).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    waiting.await.unwrap();
    let (status, headers, _) = tokio::time::timeout(
        Duration::from_secs(2),
        call(&app, browser("GET", "/", &cookies, "")),
    )
    .await
    .expect("the page answers instead of waiting for the device");
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], format!("/admin?open={ID}"));
}

// Paused time: the device stops polling, as it does while it scans for a BMS.
#[tokio::test(start_paused = true)]
async fn a_request_the_busy_device_never_takes_fails_fast_and_is_dropped() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let started = tokio::time::Instant::now();
    let (status, _, _) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "gave up after {:?}",
        started.elapsed()
    );

    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the browser stopped waiting, so the device is not asked"
    );
}

#[tokio::test]
async fn no_longer_waiting_for_the_device_drops_the_session_request() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let post = |path: &str, body: &'static str| {
        browser(
            "POST",
            &format!("/admin/devices/{ID}/{path}"),
            &cookies,
            body,
        )
    };
    call(&app, post("waiting", "on=1")).await;
    call(&app, post("open", "")).await;
    call(&app, post("waiting", "on=0")).await;

    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(json(&body)[0]["requested"], false);
    assert_eq!(checkin(&app).await["session"], false);
}

#[tokio::test]
async fn ending_takes_back_a_session_asked_for_and_the_next_ask_still_works() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let post = |path: &str| browser("POST", &format!("/admin/devices/{ID}/{path}"), &cookies, "");
    call(&app, post("open")).await;
    let (status, _, _) = call(&app, post("end")).await;
    assert_eq!(status, StatusCode::OK);

    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(json(&body)[0]["requested"], false);
    assert_eq!(checkin(&app).await["session"], false);

    call(&app, post("open")).await;
    assert_eq!(checkin(&app).await["session"], true);
}

#[tokio::test(start_paused = true)]
async fn device_status_and_view_in_device_list() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    // Initially checked in, no poll: status is "alive", view is null.
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    let list = json(&body);
    assert_eq!(list[0]["status"], "alive");
    assert_eq!(list[0]["view"], Value::Null);

    // Device starts polling: status becomes "session".
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    let list = json(&body);
    assert_eq!(list[0]["status"], "session");
}

#[tokio::test]
async fn device_view_endpoint_validation_and_reset() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    // Needs admin
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/view"),
            "",
            "view=login",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Not a screen name: empty, too long, or with characters a name has no use for
    for v in ["", &"a".repeat(65), "a%20b", "a%3Cb"] {
        let (status, _, _) = call(
            &app,
            browser(
                "POST",
                &format!("/admin/devices/{ID}/view"),
                &cookies,
                format!("view={v}"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "view={v}");
    }

    // Unknown device
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            "/admin/devices/nonexistent/view",
            &cookies,
            "view=login",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Any screen of any panel: the device's page names them, not the server
    for v in ["login", "settings", "text", "automation", "screen-2_b"] {
        let (status, _, _) = call(
            &app,
            browser(
                "POST",
                &format!("/admin/devices/{ID}/view"),
                &cookies,
                format!("view={v}"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
        assert_eq!(json(&body)[0]["view"], v);
    }

    // Ending the session resets the view to null
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    assert_eq!(json(&body)[0]["view"], Value::Null);
}

#[tokio::test]
async fn panel_cookie_is_stored_on_server_and_not_sent_to_browser() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    // Start session
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;

    // Fake device answers first request (login) and sets session cookie
    let device_task = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            // First call has no stored session cookie
            assert_eq!(job["cookie"], Value::Null);

            let reply = b"content-type: text/plain\nset-cookie: session=secret123; Path=/; HttpOnly; SameSite=Strict\n\nok".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, headers, body) =
        call(&app, browser("POST", "/api/login", &cookies, "pass=123")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"ok");
    // Set-Cookie: session=... must NOT be passed to the browser!
    assert!(headers.get(header::SET_COOKIE).is_none());
    device_task.await.unwrap();

    // Next request to device: browser sends a fake session cookie, but server sends its stored token!
    let device_task2 = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            // Must carry stored token "session=secret123"
            assert_eq!(job["cookie"], "session=secret123");

            // Logout reply
            let reply = b"content-type: text/plain\nset-cookie: session=; Path=/; Max-Age=0\n\nbye"
                .to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, headers, body) = call(&app, browser("POST", "/api/logout", &cookies, "")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"bye");
    assert!(headers.get(header::SET_COOKIE).is_none());
    device_task2.await.unwrap();

    // After logout, next request carries no cookie
    let device_task3 = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            assert_eq!(job["cookie"], Value::Null);

            let reply = b"content-type: text/plain\n\nstate".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, _, _) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(status, StatusCode::OK);
    device_task3.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn coalesced_get_requests_send_single_job_to_device() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;

    // Fake device receives only ONE job and answers it
    let device_task = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            assert_eq!(job["path"], "/api/state");

            // Delay reply slightly so both browsers are concurrently in-flight
            tokio::time::sleep(Duration::from_millis(50)).await;

            let reply = b"content-type: application/json\n\n{\"voltage\":230}".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };

    tokio::time::sleep(Duration::from_millis(20)).await;

    // Two browsers GET /api/state at once
    let b1 = {
        let app = app.clone();
        let cookies = cookies.clone();
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };
    let b2 = {
        let app = app.clone();
        let cookies = cookies.clone();
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };

    let (res1, res2) = tokio::join!(b1, b2);
    let (s1, _, body1) = res1.unwrap();
    let (s2, _, body2) = res2.unwrap();

    assert_eq!(s1, StatusCode::OK);
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(body1, b"{\"voltage\":230}");
    assert_eq!(body2, b"{\"voltage\":230}");
    device_task.await.unwrap();

    // Confirm device has no more pending jobs: poll returns NO_CONTENT after timeout
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test(start_paused = true)]
async fn cached_get_requests_served_without_device_poll_and_post_invalidates() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;

    // Device serves first GET
    let device_task = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let reply = b"content-type: application/json\n\n{\"c\":1}".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (s, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, b"{\"c\":1}");
    device_task.await.unwrap();

    // Within 1.5s (say 500ms later), next GET should be served from cache without device poll
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (s, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, b"{\"c\":1}");

    // POST request arrives: goes to device, and invalidates cache
    let device_post = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            assert_eq!(job["method"], "POST");
            let reply = b"content-type: text/plain\n\nok".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (s, _, body) = call(&app, browser("POST", "/api/switch", &cookies, "on=1")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, b"ok");
    device_post.await.unwrap();

    // Now GET /api/state should NOT come from cache even though < 1.5s since last GET, because POST invalidated it!
    let device_get2 = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let reply = b"content-type: application/json\n\n{\"c\":2}".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (s, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, b"{\"c\":2}");
    device_get2.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn gateway_timeout_is_not_cached_and_next_request_goes_to_device() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;

    // Device starts polling to be online
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Browser requests GET /api/state, but device does not pick it up -> 504 Gateway Timeout
    let (s, _, _) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT);

    // Immediately after 504, next GET /api/state must NOT return cached 504; it must go to device!
    let device_task = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, _, job) = call(&app, device("GET", "/device/next", SECRET, "")).await;
            assert_eq!(status, StatusCode::OK);
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let reply = b"content-type: application/json\n\n{\"fresh\":true}".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(&app, request).await;
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (s, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, b"{\"fresh\":true}");
    device_task.await.unwrap();
}

#[tokio::test]
async fn ending_session_releases_coalesced_browsers_at_once() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;

    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;

    // Start poll to be online
    let _device_poll = {
        let app = app.clone();
        tokio::spawn(async move { call(&app, device("GET", "/device/next", SECRET, "")).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Two browsers GET /api/state at once
    let b1 = {
        let app = app.clone();
        let cookies = cookies.clone();
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };
    let b2 = {
        let app = app.clone();
        let cookies = cookies.clone();
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };

    tokio::time::sleep(Duration::from_millis(50)).await;

    // End session
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;

    let (res1, res2) = tokio::join!(b1, b2);
    let (s1, h1, _) = res1.unwrap();
    let (s2, h2, _) = res2.unwrap();

    assert_eq!(s1, StatusCode::SEE_OTHER);
    assert_eq!(h1[header::LOCATION], format!("/admin?open={ID}"));
    assert_eq!(s2, StatusCode::SEE_OTHER);
    assert_eq!(h2[header::LOCATION], format!("/admin?open={ID}"));

    // Next poll by device learns the session ended
    let (status, _, _) = call(&app, device("GET", "/device/next", SECRET, "")).await;
    assert_eq!(status, StatusCode::GONE);
}

/// One long poll of the device: its status and the job, if any.
async fn poll(app: &App) -> (StatusCode, Value) {
    let (status, _, body) = call(app, device("GET", "/device/next", SECRET, "")).await;
    let job = if body.is_empty() {
        Value::Null
    } else {
        json(&body)
    };
    (status, job)
}

/// The device answers job `rid` with `body`.
async fn answer(app: &App, rid: &str, body: &str) {
    let reply = format!("content-type: text/plain\n\n{body}");
    let mut request = device("POST", &format!("/device/reply/{rid}"), SECRET, reply);
    request
        .headers_mut()
        .insert("x-status", "200".parse().unwrap());
    assert_eq!(call(app, request).await.0, StatusCode::NO_CONTENT);
}

async fn listed_online(app: &App, cookies: &str) -> bool {
    let (_, _, body) = call(app, browser("GET", "/admin/api/devices", cookies, "")).await;
    json(&body)[0]["online"].as_bool().unwrap()
}

// Paused time: polls end after POLL.
#[tokio::test(start_paused = true)]
async fn a_device_told_its_session_ended_is_not_online() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    // Ended while the device is between polls.
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    assert_eq!(poll(&app).await.0, StatusCode::GONE);
    assert!(!listed_online(&app, &cookies).await);
}

#[tokio::test(start_paused = true)]
async fn an_end_the_device_never_heard_does_not_end_its_next_session() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    // The device has gone (its own owner ended it) when the admin ends it too.
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    assert_eq!(checkin(&app).await["session"], true);
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn forgetting_a_device_in_a_session_ends_it() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    let polling = {
        let app = app.clone();
        tokio::spawn(async move { poll(&app).await.0 })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/forget"), &cookies, ""),
    )
    .await;
    let status = tokio::time::timeout(Duration::from_secs(2), polling).await;
    assert_eq!(
        status.expect("the poll ends at once").unwrap(),
        StatusCode::GONE
    );
}

#[tokio::test(start_paused = true)]
async fn a_started_session_is_no_longer_asked_for_after_a_restart() {
    let dir = data_dir();
    let app = App::new(config(dir.clone())).unwrap();
    checkin(&app).await;
    let cookies = admin(&app).await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    assert_eq!(checkin(&app).await["session"], true);
    poll(&app).await;
    let restarted = App::new(config(dir)).unwrap();
    let session = checkin(&restarted).await["session"].clone();
    assert_eq!(session, false);
}

#[test]
fn a_devices_file_it_cannot_read_stops_the_start_and_stays_as_it_was() {
    let dir = data_dir();
    let file = dir.join("devices.json");
    std::fs::write(&file, "{ not json").unwrap();
    assert!(App::new(config(dir)).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
}

#[test]
fn no_devices_file_is_no_devices_and_one_it_cannot_open_stops_the_start() {
    let dir = data_dir();
    std::fs::remove_file(dir.join("devices.json")).unwrap();
    assert!(App::new(config(dir.clone())).is_ok(), "a first start");
    std::fs::create_dir(dir.join("devices.json")).unwrap();
    assert!(App::new(config(dir)).is_err());
}

#[tokio::test(start_paused = true)]
async fn a_read_nobody_waits_for_is_not_joined_by_the_next_browser() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    // This browser gives up before the device polls; the device skips its job.
    let gave_up = tokio::time::timeout(
        Duration::from_secs(1),
        call(&app, browser("GET", "/api/state", &cookies, "")),
    )
    .await;
    assert!(gave_up.is_err());
    let device = {
        let app = app.clone();
        tokio::spawn(async move {
            let (status, job) = poll(&app).await;
            assert_eq!(status, StatusCode::OK);
            answer(&app, job["rid"].as_str().unwrap(), "fresh").await;
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"fresh".as_slice())
    );
    device.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_read_answered_after_a_change_is_not_cached() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    let device = {
        let app = app.clone();
        tokio::spawn(async move {
            let (_, read) = poll(&app).await;
            let (_, change) = poll(&app).await;
            answer(&app, change["rid"].as_str().unwrap(), "saved").await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            answer(&app, read["rid"].as_str().unwrap(), "before").await;
            let (status, again) = poll(&app).await;
            assert_eq!(status, StatusCode::OK, "the second read reaches the device");
            answer(&app, again["rid"].as_str().unwrap(), "after").await;
        })
    };
    let read = {
        let app = app.clone();
        let cookies = cookies.clone();
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (status, _, _) = call(&app, browser("POST", "/api/messages", &cookies, "a=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read.await.unwrap().2, b"before");
    let (_, _, body) = call(&app, browser("GET", "/api/state", &cookies, "")).await;
    assert_eq!(body, b"after");
    device.await.unwrap();
}

#[tokio::test]
async fn hardware_bound_id_with_pending_key_lifecycle() {
    let app = app();
    // 1. A device checks in
    checkin(&app).await;
    let cookies = admin(&app).await;
    let list_devices = |app: App, cookies: String| async move {
        let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
        json(&body)
    };
    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(devices.as_array().unwrap().len(), 1);
    assert_eq!(devices[0]["id"], ID);
    assert_eq!(devices[0]["pending_key"], false);

    // 2. The same id with a new secret gets 403 and no second device appears
    let new_secret = "99887766554433221100aabbccddeeff";
    let (status, _, _) = call(&app, device("POST", "/device/checkin", new_secret, "")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(
        devices.as_array().unwrap().len(),
        1,
        "no second device appears"
    );
    // 3. The admin sees pending_key
    assert_eq!(devices[0]["id"], ID);
    assert_eq!(devices[0]["pending_key"], true);

    // Reject-key clears it
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/reject-key"),
            &cookies,
            "",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(devices[0]["pending_key"], false);

    // Same id with new secret gets 403 again, pending_key is set again
    let (status, _, _) = call(&app, device("POST", "/device/checkin", new_secret, "")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(devices[0]["pending_key"], true);

    // 4. Accept-key -> the new secret works and the old one gets 403
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/accept-key"),
            &cookies,
            "",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(devices[0]["pending_key"], false);

    // New secret works now!
    let (status, _, _) = call(
        &app,
        device(
            "POST",
            "/device/checkin",
            new_secret,
            "name=New&version=0.2.0",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Old secret gets 403
    let (status, _, _) = call(&app, device("POST", "/device/checkin", SECRET, "")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 5. An unknown id is refused: the admin adds devices now
    let other_id = "aabbccddeeff0011";
    let other_secret = "11223344556677889900aabbccddeeff";
    let req = Request::builder()
        .method("POST")
        .uri("/device/checkin")
        .header("x-device-id", other_id)
        .header("x-device-secret", other_secret)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("name=Other&version=1.0.0"))
        .unwrap();
    let (status, _, _) = call(&app, req).await;
    // Devices no longer register themselves: the admin adds them.
    assert_eq!(status, StatusCode::FORBIDDEN);
    let devices = list_devices(app.clone(), cookies.clone()).await;
    assert_eq!(devices.as_array().unwrap().len(), 1);
}

fn device_as(method: &str, uri: &str, id: &str, secret: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-device-id", id)
        .header("x-device-secret", secret)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("name=x&version=1"))
        .unwrap()
}

/// Adds a device as the admin; its id.
async fn add_device(app: &App, cookies: &str, form: &str) -> String {
    let (status, _, body) = call(
        app,
        browser("POST", "/admin/devices", cookies, form.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    json(&body)["id"].as_str().unwrap().to_string()
}

async fn listed(app: &App, cookies: &str, id: &str) -> Value {
    let (_, _, body) = call(
        app,
        from_outside(browser("GET", "/admin/api/devices", cookies, "")),
    )
    .await;
    json(&body)
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == id)
        .cloned()
        .unwrap()
}

#[tokio::test]
async fn an_unknown_device_is_refused_and_not_listed() {
    let app = app();
    let (status, _, _) = call(
        &app,
        device_as("POST", "/device/checkin", "fedcba9876543210", SECRET),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let cookies = admin(&app).await;
    let (_, _, body) = call(&app, browser("GET", "/admin/api/devices", &cookies, "")).await;
    let ids: Vec<Value> = json(&body)
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].clone())
        .collect();
    assert_eq!(ids, vec![Value::from(ID)]);
}

#[tokio::test]
async fn only_the_admin_adds_a_device() {
    let app = app();
    let (status, _, _) = call(&app, browser("POST", "/admin/devices", "", "name=x")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_added_device_is_waited_for_and_its_build_carries_what_the_admin_gave() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(
        &app,
        &cookies,
        "label=Дача&divider_top_ohm=268600&divider_bottom_ohm=10000&mains2=1",
    )
    .await;
    let device = listed(&app, &cookies, &id).await;
    assert_eq!(
        (device["label"].as_str(), device["waiting"].as_bool()),
        (Some("Дача"), Some(true))
    );
    let env: Vec<(String, String)> =
        serde_json::from_value(device["build"]["env"].clone()).unwrap();
    let names: Vec<&str> = env.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "REMOTE_SERVER",
            "DEVICE_ID",
            "DEVICE_SECRET",
            "DIVIDER_TOP_OHM",
            "DIVIDER_BOTTOM_OHM",
            "MAINS2"
        ]
    );
    assert_eq!(
        (env[0].1.as_str(), env[1].1.as_str(), env[3].1.as_str()),
        ("https://iot.example.com", id.as_str(), "268600")
    );
    let command = device["build"]["command"].as_str().unwrap();
    assert!(
        command.starts_with("REMOTE_SERVER=https://iot.example.com DEVICE_ID=")
            && command.ends_with("MAINS2=1 ./flash.sh --image"),
        "{command}"
    );
    // The device self-registered the old way has no build.
    assert_eq!(listed(&app, &cookies, ID).await["build"], Value::Null);
}

#[tokio::test]
async fn an_added_device_checks_in_with_its_built_in_secret_and_no_other() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(&app, &cookies, "label=Дача").await;
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    let secret = env
        .iter()
        .find(|(name, _)| name == "DEVICE_SECRET")
        .unwrap()
        .1
        .clone();
    let (status, _, _) = call(&app, device_as("POST", "/device/checkin", &id, &secret)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = call(
        &app,
        device_as("POST", "/device/checkin", &id, &"0".repeat(32)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A wrong secret is just refused: there is no new key to accept.
    assert_eq!(listed(&app, &cookies, &id).await["pending_key"], false);
}

#[tokio::test]
async fn a_bad_divider_is_refused_when_the_device_is_added() {
    let app = app();
    let cookies = admin(&app).await;
    let (status, _, body) = call(
        &app,
        browser("POST", "/admin/devices", &cookies, "divider_top_ohm=268600"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json(&body)["error"]
        .as_str()
        .unwrap()
        .contains("DIVIDER_BOTTOM_OHM"));
}

#[tokio::test]
async fn a_build_script_gets_the_build_with_the_token_the_server_made() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(&app, &cookies, "mains2=1").await;
    let token = build_token(&app, &cookies).await;
    assert!(token.len() >= 32, "{token}");
    let fetch = |id: &str, token: &str| {
        from_outside(
            Request::builder()
                .uri(format!("/build/{id}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert_eq!(
        call(&app, fetch(&id, "wrong")).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, body) = call(&app, fetch(&id, &token)).await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8(body).unwrap();
    assert!(
        text.starts_with("REMOTE_SERVER=https://iot.example.com\nDEVICE_ID="),
        "{text}"
    );
    assert!(text.ends_with("MAINS2=1\n"), "{text}");
    assert_eq!(call(&app, fetch(ID, &token)).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_build_script_adds_a_device_with_the_build_token_and_gets_its_build() {
    let app = app();
    let cookies = admin(&app).await;
    let token = build_token(&app, &cookies).await;
    let with = |method: &str, uri: String, token: &str, body: &'static str| {
        from_outside(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    let form = "label=b8%3Ad6&divider_top_ohm=302100&divider_bottom_ohm=10010";
    assert_eq!(
        call(&app, with("POST", "/admin/devices".into(), "wrong", form))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, body) = call(&app, with("POST", "/admin/devices".into(), &token, form)).await;
    assert_eq!(status, StatusCode::OK);
    let id = json(&body)["id"].as_str().unwrap().to_string();

    let (status, _, body) = call(&app, with("GET", format!("/build/{id}"), &token, "")).await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8(body).unwrap();
    assert!(
        text.ends_with("DIVIDER_TOP_OHM=302100\nDIVIDER_BOTTOM_OHM=10010\n"),
        "{text}"
    );
    let listed = listed(&app, &cookies, &id).await;
    assert_eq!(
        (listed["label"].as_str(), listed["waiting"].as_bool()),
        (Some("b8:d6"), Some(true))
    );
}

#[tokio::test]
async fn settings_given_with_a_new_device_come_with_its_build_and_stay() {
    let dir = data_dir();
    let app = App::new(config(dir.clone())).unwrap();
    let cookies = admin(&app).await;
    let token = build_token(&app, &cookies).await;
    let with = |method: &str, uri: String, body: &'static str| {
        from_outside(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    let half = "wifi_ssid=home&bot_chat_id=-1005";
    let (status, _, body) = call(&app, with("POST", "/admin/devices".into(), half)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        json(&body)["error"]
            .as_str()
            .unwrap()
            .starts_with("BOT_TOKEN"),
        "{}",
        String::from_utf8_lossy(&body)
    );

    let form = "wifi_ssid=home+net&wifi_password=12312312&bot_token=123456789%3AAAHabcdefghijklmnopqrstuvwxyz0123\
        &bot_chat_id=-1005&page_password=open+sesame&time_zone=UTC0&mqtt_enabled=1&mqtt_host=";
    let (status, _, body) = call(&app, with("POST", "/admin/devices".into(), form)).await;
    assert_eq!(status, StatusCode::OK);
    let id = json(&body)["id"].as_str().unwrap().to_string();
    let expected = "WIFI_SSID=home net\nWIFI_PASSWORD=12312312\nBOT_TOKEN=123456789:AAHabcdefghijklmnopqrstuvwxyz0123\n\
        BOT_CHAT_ID=-1005\nPAGE_PASSWORD=open sesame\nTIME_ZONE=UTC0\nMQTT_ENABLED=1\nMQTT_HOST=homeassistant.local\n\
        MQTT_PORT=1883\nMQTT_USER=mqttuser\nMQTT_PASSWORD=passwdpasswd\n";

    let restarted = App::new(config(dir)).unwrap();
    let (status, _, body) = call(&restarted, with("GET", format!("/build/{id}"), "")).await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8(body).unwrap();
    assert!(text.ends_with(expected), "{text}");
}

#[tokio::test]
async fn an_admin_stays_logged_in_across_browser_and_server_restarts() {
    let dir = data_dir();
    let app = App::new(config(dir.clone())).unwrap();
    let solved = captcha(&app).await;
    let (_, headers, _) = call(
        &app,
        login(&format!("password=correct+horse+battery&altcha={solved}")),
    )
    .await;
    let set = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(
        set.contains("Max-Age=34560000"),
        "the browser keeps it after closing: {set}"
    );
    let cookies = set.split(';').next().unwrap().to_string();
    let stored = std::fs::read_to_string(dir.join("admin-sessions.json")).unwrap();
    assert!(
        !stored.contains(cookies.split('=').nth(1).unwrap()),
        "only the token's hash is stored"
    );

    let restarted = App::new(config(dir)).unwrap();
    let (status, _, _) = call(
        &restarted,
        browser("GET", "/admin/api/devices", &cookies, ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = call(
        &restarted,
        browser("GET", "/admin/api/devices", "svitlo_admin=forged", ""),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_build_token_outlives_a_restart_and_only_the_admin_sees_it() {
    let dir = data_dir();
    let app = App::new(config(dir.clone())).unwrap();
    let cookies = admin(&app).await;
    let token = build_token(&app, &cookies).await;
    assert_eq!(
        call(&app, browser("GET", "/admin/api/build-token", "", ""))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let restarted = App::new(config(dir)).unwrap();
    let cookies = admin(&restarted).await;
    assert_eq!(build_token(&restarted, &cookies).await, token);
}

#[tokio::test]
async fn the_admin_labels_a_device_and_the_device_cannot_change_it() {
    let app = app();
    let cookies = admin(&app).await;
    let form = "label=%D0%94%D0%B0%D1%87%D0%B0&note=%D0%A9%D0%B8%D1%82%D0%BE%D0%BA%20%D1%83%20%D0%B3%D0%B0%D1%80%D0%B0%D0%B6%D1%96";
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/label"),
            &cookies,
            form.to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // The device's own check-in carries its own name; the label stays.
    checkin(&app).await;
    let device = listed(&app, &cookies, ID).await;
    assert_eq!(
        (device["label"].as_str(), device["note"].as_str()),
        (Some("Дача"), Some("Щиток у гаражі"))
    );
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            &format!("/admin/devices/{ID}/label"),
            "",
            form.to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = call(
        &app,
        browser(
            "POST",
            "/admin/devices/fedcba9876543210/label",
            &cookies,
            form.to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_device_added_with_a_name_and_a_note_is_labelled_with_them() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(&app, &cookies, "label=%D0%94%D0%B0%D1%87%D0%B0&note=x").await;
    let device = listed(&app, &cookies, &id).await;
    assert_eq!(
        (
            device["label"].as_str(),
            device["note"].as_str(),
            device["name"].as_str()
        ),
        (Some("Дача"), Some("x"), Some(""))
    );
}

#[tokio::test]
async fn the_admin_changes_an_added_devices_build_and_a_bad_change_keeps_the_old_one() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(
        &app,
        &cookies,
        "label=Дача&divider_top_ohm=268600&divider_bottom_ohm=10000",
    )
    .await;
    let env = |device: Value| -> Vec<(String, String)> {
        serde_json::from_value(device["build"]["env"].clone()).unwrap()
    };
    let secret = env(listed(&app, &cookies, &id).await)[2].clone();
    let change = |id: &str, cookies: &str, form: &str| {
        browser(
            "POST",
            &format!("/admin/devices/{id}/build"),
            cookies,
            form.to_string(),
        )
    };

    let form = "divider_top_ohm=302700&divider_bottom_ohm=9938&mains2=1\
        &bot_token=123456789%3AAAHabcdefghijklmnopqrstuvwxyz0123&bot_chat_id=-5341119753&mqtt_enabled=1&mqtt_host=ha.lan";
    let (status, _, body) = call(&app, change(&id, &cookies, form)).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let device = listed(&app, &cookies, &id).await;
    assert_eq!(
        device["label"], "Дача",
        "the label is not part of the build"
    );
    let changed = env(device);
    assert_eq!(changed[2], secret, "the identity stays");
    let names: Vec<&str> = changed.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names[3..9],
        [
            "DIVIDER_TOP_OHM",
            "DIVIDER_BOTTOM_OHM",
            "MAINS2",
            "BOT_TOKEN",
            "BOT_CHAT_ID",
            "MQTT_ENABLED"
        ]
    );
    assert_eq!(
        (changed[3].1.as_str(), changed[7].1.as_str()),
        ("302700", "-5341119753")
    );
    assert!(changed.contains(&("MQTT_HOST".to_string(), "ha.lan".to_string())));

    let (status, _, body) = call(&app, change(&id, &cookies, "bot_chat_id=-5341119753")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json(&body)["error"]
        .as_str()
        .unwrap()
        .starts_with("BOT_TOKEN"));
    assert_eq!(env(listed(&app, &cookies, &id).await), changed);

    assert_eq!(
        call(&app, change(&id, "", "mains2=1")).await.0,
        StatusCode::UNAUTHORIZED
    );
    // A device that registered itself has no build to change.
    assert_eq!(
        call(&app, change(ID, &cookies, "mains2=1")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, change("0123456789abcdef", &cookies, "mains2=1"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

async fn checkin_started(app: &App) -> Value {
    let request = device(
        "POST",
        "/device/checkin",
        SECRET,
        "name=x&version=0.1.0&start=1",
    );
    let (status, _, body) = call(app, request).await;
    assert_eq!(status, StatusCode::OK);
    json(&body)
}

// Paused time: polls end after POLL.
#[tokio::test(start_paused = true)]
async fn a_device_that_restarts_in_a_session_goes_back_to_it_at_once() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    // Out of a session, a start does not open one.
    assert_eq!(checkin_started(&app).await["session"], false);
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    assert_eq!(checkin(&app).await["session"], true);
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    // A setting that restarts the device (input 2, a firmware update).
    assert_eq!(
        checkin_started(&app).await["session"],
        true,
        "the panel is still open"
    );
    assert_eq!(poll(&app).await.0, StatusCode::NO_CONTENT);
    // Ended by the admin, the next start stays out.
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/end"), &cookies, ""),
    )
    .await;
    assert_eq!(checkin_started(&app).await["session"], false);
}

// Paused time: polls end after POLL.
#[tokio::test(start_paused = true)]
async fn the_poll_of_a_device_that_restarted_takes_nothing_for_it() {
    let app = app();
    checkin(&app).await;
    let cookies = admin(&app).await;
    call(
        &app,
        browser("POST", &format!("/admin/devices/{ID}/open"), &cookies, ""),
    )
    .await;
    // The poll it left open when it restarted: nobody reads its answer.
    let gone = {
        let app = app.clone();
        tokio::spawn(async move { poll(&app).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    checkin_started(&app).await;
    let browser_side = {
        let (app, cookies) = (app.clone(), cookies.clone());
        tokio::spawn(async move { call(&app, browser("GET", "/api/state", &cookies, "")).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, job) = poll(&app).await;
    assert_eq!(
        (status, job["path"].as_str()),
        (StatusCode::OK, Some("/api/state")),
        "the restarted device gets the read"
    );
    assert_ne!(gone.await.unwrap().0, StatusCode::OK);
    answer(&app, job["rid"].as_str().unwrap(), "fresh").await;
    let (status, _, body) = browser_side.await.unwrap();
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"fresh".as_slice())
    );
}

#[tokio::test]
async fn a_pack_without_a_bms_goes_into_the_build_and_a_wrong_one_is_refused() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(&app, &cookies, "pack_chemistry=lifepo4&pack_cells=16").await;
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    assert_eq!(
        env[3..],
        [
            ("PACK_CHEMISTRY".to_string(), "lifepo4".to_string()),
            ("PACK_CELLS".into(), "16".into())
        ]
    );
    let change = |form: &str| {
        browser(
            "POST",
            &format!("/admin/devices/{id}/build"),
            &cookies,
            form.to_string(),
        )
    };
    for (form, error) in [
        ("pack_chemistry=lifepo4", "задайте обидва"),
        ("pack_chemistry=lifepo4&pack_cells=40", "PACK_CELLS"),
        ("pack_chemistry=nicd&pack_cells=4", "PACK_CHEMISTRY"),
    ] {
        let (status, _, body) = call(&app, change(form)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{form}");
        assert!(
            json(&body)["error"].as_str().unwrap().starts_with(error),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    assert_eq!(env.len(), 5, "a refused change keeps the pack: {env:?}");
    assert_eq!(call(&app, change("")).await.0, StatusCode::OK);
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    assert_eq!(env.len(), 3, "no pack given: none built in: {env:?}");
}

#[tokio::test]
async fn the_boards_pins_go_into_the_build_and_a_wrong_one_is_refused() {
    let app = app();
    let cookies = admin(&app).await;
    let id = add_device(&app, &cookies, "pin_mains1=13&pin_mains2=35&pin_battery=36").await;
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    assert_eq!(
        env[3..],
        [
            ("PIN_MAINS1".to_string(), "13".to_string()),
            ("PIN_MAINS2".into(), "35".into()),
            ("PIN_BATTERY".into(), "36".into())
        ]
    );
    // The breadboard's are what a build without pins has.
    let change = |form: &str| {
        browser(
            "POST",
            &format!("/admin/devices/{id}/build"),
            &cookies,
            form.to_string(),
        )
    };
    assert_eq!(
        call(&app, change("pin_mains1=4&pin_mains2=27&pin_battery=34"))
            .await
            .0,
        StatusCode::OK
    );
    let env: Vec<(String, String)> =
        serde_json::from_value(listed(&app, &cookies, &id).await["build"]["env"].clone()).unwrap();
    assert_eq!(env.len(), 3, "{env:?}");
    for (form, error) in [
        ("pin_mains1=13", "задайте всі три"),
        (
            "pin_mains1=12&pin_mains2=35&pin_battery=36",
            "PIN_MAINS1: GPIO12",
        ),
    ] {
        let (status, _, body) = call(&app, change(form)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            json(&body)["error"].as_str().unwrap().starts_with(error),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
}

/// A build script's call: the build token, and a body as it is.
fn script(method: &str, uri: String, token: &str, body: impl Into<Body>) -> Request<Body> {
    from_outside(
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body.into())
            .unwrap(),
    )
}

#[tokio::test]
async fn a_build_script_changes_an_added_devices_build_with_the_build_token() {
    let app = app();
    let cookies = admin(&app).await;
    let token = build_token(&app, &cookies).await;
    let id = add_device(&app, &cookies, "pin_mains1=27&pin_mains2=4&pin_battery=34").await;
    let uri = format!("/admin/devices/{id}/build");
    let swapped = "pin_mains1=4&pin_mains2=27&pin_battery=34&mains2=1";

    let (status, _, _) = call(&app, script("POST", uri.clone(), "wrong", swapped)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = call(&app, script("POST", uri, &token, swapped)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, body) = call(&app, script("GET", format!("/build/{id}"), &token, "")).await;
    let text = String::from_utf8(body).unwrap();
    assert!(text.contains("MAINS2=1\n"), "{text}");
    assert!(!text.contains("PIN_MAINS1=27"), "{text}");
}

#[tokio::test]
async fn a_build_script_sends_a_device_its_own_image_through_a_session() {
    let app = app();
    let cookies = admin(&app).await;
    let token = build_token(&app, &cookies).await;
    let id = add_device(&app, &cookies, "").await;
    let env = listed(&app, &cookies, &id).await["build"]["env"].clone();
    let secret = env[2][1].as_str().unwrap().to_string();
    let uri = format!("/build/{id}/image");
    let image = format!("\u{1}firmware {id} more");

    let (status, _, _) = call(&app, script("POST", uri.clone(), "wrong", image.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Built for another device: it would take that one's identity.
    let other = format!("\u{1}firmware {} more", "f".repeat(id.len()));
    let (status, _, _) = call(&app, script("POST", uri.clone(), &token, other)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(listed(&app, &cookies, &id).await["requested"], false);
    // One that registered itself has no build.
    let own = format!("firmware {ID}");
    let (status, _, _) = call(
        &app,
        script("POST", format!("/build/{ID}/image"), &token, own),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Out of a session: one is asked for, the script comes back later.
    let (status, _, _) = call(&app, script("POST", uri.clone(), &token, image.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(listed(&app, &cookies, &id).await["requested"], true);

    let device_side = {
        let (app, id) = (app.clone(), id.clone());
        tokio::spawn(async move {
            let (_, _, job) = call(&app, device_as("GET", "/device/next", &id, &secret)).await;
            let job = json(&job);
            let rid = job["rid"].as_str().unwrap().to_string();
            let body = format!("/device/body/{rid}");
            let (_, _, body) = call(&app, device_as("GET", &body, &id, &secret)).await;
            let mut reply = device_as("POST", &format!("/device/reply/{rid}"), &id, &secret);
            reply
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            *reply.body_mut() =
                Body::from("content-type: application/json\n\n{\"version\":\"v9\"}");
            call(&app, reply).await;
            (job, body)
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, _, body) = call(&app, script("POST", uri, &token, image.clone())).await;
    let (job, sent) = device_side.await.unwrap();
    assert_eq!(
        (&job["method"], &job["path"]),
        (&"POST".into(), &"/api/ota".into())
    );
    assert_eq!(sent, image.as_bytes());
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json(&body)["version"], "v9");
}
