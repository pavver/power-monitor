//! The agents' door: the same server, reached only from the machine it runs
//! on, where everything the admin can do needs no login.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use remote_server::{App, Config};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const ID: &str = "0123456789abcdef";
const SECRET: &str = "00112233445566778899aabbccddeeff";

/// A server that knows the test device (it registered itself, the old way).
fn app() -> App {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "agent-{}-{}",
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
    App::new(Config {
        admin_password: "correct horse battery".into(),
        data: Some(dir),
        login_work: remote_server::captcha::Work::TRIVIAL,
    })
    .unwrap()
}

async fn call(router: Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, body.to_vec())
}

fn get(uri: &str, cookies: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap()
}

fn device(method: &str, uri: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-device-id", ID)
        .header("x-device-secret", SECRET)
        .body(body.into())
        .unwrap()
}

#[tokio::test]
async fn the_agents_door_needs_no_login_and_the_public_one_still_does() {
    let app = app();
    let journal = format!("/admin/api/devices/{ID}/journal");
    for uri in ["/admin/api/devices", "/admin/api/features", &journal] {
        let (status, _) = call(app.clone().router(), get(uri, "")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        let (status, _) = call(app.clone().agent_router(None), get(uri, "")).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
    }

    let (status, body) = call(
        app.clone().agent_router(None),
        get("/admin/api/devices", ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(list[0]["id"], ID);
}

#[tokio::test]
async fn an_agent_reaches_a_devices_panel_through_its_door() {
    let app = app();
    let open = Request::post(format!("/admin/devices/{ID}/open"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = call(app.clone().agent_router(None), open).await;
    assert_eq!(status, StatusCode::OK);
    let waiting = Request::post(format!("/admin/devices/{ID}/waiting"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("on=1"))
        .unwrap();
    let (status, body) = call(app.clone().agent_router(None), waiting).await;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"{}"[..]));
    call(
        app.clone().router(),
        device("POST", "/device/checkin", "version=1"),
    )
    .await;

    let device_side = {
        let app = app.clone();
        tokio::spawn(async move {
            let (_, job) = call(app.clone().router(), device("GET", "/device/next", "")).await;
            let job: Value = serde_json::from_slice(&job).unwrap();
            let rid = job["rid"].as_str().unwrap().to_string();
            let reply = b"content-type: application/json\n\n[]".to_vec();
            let mut request = device("POST", &format!("/device/reply/{rid}"), reply);
            request
                .headers_mut()
                .insert("x-status", "200".parse().unwrap());
            call(app.router(), request).await;
            job
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;

    let picked = format!("svitlo_device={ID}");
    let (status, body) = call(
        app.clone().agent_router(None),
        get("/api/networks", &picked),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"[]");
    assert_eq!(device_side.await.unwrap()["path"], "/api/networks");

    let (status, _) = call(app.router(), get("/api/networks", &picked)).await;
    assert_eq!(
        status,
        StatusCode::SEE_OTHER,
        "the public door still needs the admin"
    );
}

/// The door's own address is no address for a device: a build made through
/// it would call 127.0.0.1 and never reach the server. The door names the
/// public one it was given, or none at all.
#[tokio::test]
async fn builds_through_the_door_call_the_public_server() {
    let app = app();
    let add = Request::post("/admin/devices")
        .header(header::HOST, "127.0.0.1:8081")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("label=Dacha"))
        .unwrap();
    let (status, body) = call(app.clone().agent_router(None), add).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let id = serde_json::from_slice::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let build_of = |list: Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == id.as_str())
            .unwrap()["build"]
            .clone()
    };
    let listed = |public: Option<&str>| {
        let router = app.clone().agent_router(public.map(str::to_string));
        let request = Request::get("/admin/api/devices")
            .header(header::HOST, "127.0.0.1:8081")
            .body(Body::empty())
            .unwrap();
        async move {
            let (_, body) = call(router, request).await;
            serde_json::from_slice::<Value>(&body).unwrap()
        }
    };

    let build = build_of(listed(Some("https://svitlo.example.com")).await);
    assert_eq!(
        build["env"][0],
        serde_json::json!(["REMOTE_SERVER", "https://svitlo.example.com"])
    );
    assert_eq!(build_of(listed(None).await), Value::Null);
}
