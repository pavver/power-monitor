//! `ADMIN_PASSWORD=… [BIND=127.0.0.1:8080] [AGENT_BIND=…] [DATA_DIR=./data] remote-server`
//! Point Cloudflare Tunnel (or any HTTPS proxy) at BIND; server/Dockerfile
//! bundles both. AGENT_BIND, when set, is the agents' door: everything the
//! admin can do, without a login, so only this machine may reach it (the
//! compose file publishes it on the host's 127.0.0.1 alone). PUBLIC_SERVER
//! (`https://…`, the address devices call) goes into builds made through
//! that door; without it the door shows none.

use std::path::PathBuf;

use remote_server::{App, Config};

#[tokio::main]
async fn main() {
    let admin_password = std::env::var("ADMIN_PASSWORD").unwrap_or_default();
    if admin_password.len() < 12 {
        eprintln!("ADMIN_PASSWORD must be set, at least 12 characters");
        std::process::exit(2);
    }
    let bind = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let data = PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| "data".into()));
    if let Err(error) = std::fs::create_dir_all(&data) {
        eprintln!("DATA_DIR {}: {error}", data.display());
        std::process::exit(2);
    }
    let app = App::new(Config {
        admin_password,
        data: Some(data),
        login_work: remote_server::captcha::Work::LOGIN,
    })
    .unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let listener = listen("BIND", &bind).await;
    if let Ok(agents) = std::env::var("AGENT_BIND") {
        let door = listen("AGENT_BIND", &agents).await;
        let router = app
            .clone()
            .agent_router(std::env::var("PUBLIC_SERVER").ok());
        tokio::spawn(async move {
            if let Err(error) = axum::serve(door, router).await {
                eprintln!("AGENT_BIND: {error}");
            }
        });
    }
    axum::serve(listener, app.router())
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("waiting for Ctrl-C: {error}");
            }
        })
        .await
        .unwrap_or_else(|error| {
            eprintln!("serving: {error}");
            std::process::exit(1);
        });
}

async fn listen(name: &str, address: &str) -> tokio::net::TcpListener {
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .unwrap_or_else(|error| {
            eprintln!("{name} {address}: {error}");
            std::process::exit(2);
        });
    eprintln!("{name}: listening on {address}");
    listener
}
