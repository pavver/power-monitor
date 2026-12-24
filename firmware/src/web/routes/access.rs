//! Who may use the panel, and starting over: login, the password, the
//! factory reset and a firmware update.

use super::*;
use crate::locks::held;

/// Login, the page password, the firmware and the reset.
pub(in crate::web) fn access(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    sessions(server, auth)?;
    password(server, auth)?;
    firmware(server, auth, d)
}

/// Logging in and out of the panel.
fn sessions(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    let a = auth.clone();
    server.fn_handler::<anyhow::Error, _>("/api/login", Method::Post, move |mut req| {
        if crate::web::foreign(&req) {
            return respond(req, Err(crate::web::FOREIGN.into()));
        }
        let reply = read_body(&mut req, MAX_FORM).and_then(|body| login(&a, &body));
        respond(req, reply)
    })?;

    let a = auth.clone();
    server.fn_handler::<anyhow::Error, _>("/api/logout", Method::Post, move |req| {
        if crate::web::foreign(&req) {
            return respond(req, Err(crate::web::FOREIGN.into()));
        }
        held(&a.sessions).close(req.header("Cookie"));
        respond(
            req,
            Ok(Answer {
                body: json_text(&"bye"),
                cookie: Some(expired_cookie()),
            }),
        )
    })?;
    Ok(())
}

/// Setting the panel's password, or switching it off.
fn password(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    let a = auth.clone();
    post(server, auth, "/api/password", move |body| {
        let password = NewPassword::from_form(body).map_err(|e| e.to_string())?;
        a.settings
            .save_password(Some(PasswordHash::new(&password, random())))
            .map_err(|e| e.to_string())?;
        // Everyone else has to log in with the new password; this browser stays in.
        held(&a.sessions).close_all();
        Ok(Answer {
            body: json_text(&"saved"),
            cookie: Some(a.open_session()),
        })
    })?;

    let a = auth.clone();
    post(server, auth, "/api/password/off", move |_| {
        a.settings.save_password(None).map_err(|e| e.to_string())?;
        held(&a.sessions).close_all();
        json(&"off")
    })
}

/// Starting over: a factory reset, or a firmware update.
fn firmware(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    crate::web::accept_seeing(
        server,
        auth,
        "/api/factory-reset",
        MAX_FORM,
        move |_, _, via_relay| {
            // It forgets the Wi-Fi: a device far away would never be heard again.
            if via_relay {
                return Err("Скинути налаштування можна лише на самому пристрої.".into());
            }
            dev.settings.factory_reset().map_err(|e| e.to_string())?;
            restart_soon();
            json(&"reset")
        },
    )?;

    let (a, dev) = (auth.clone(), d.clone());
    server.fn_handler::<anyhow::Error, _>("/api/ota", Method::Post, move |mut req| {
        if crate::web::foreign(&req) {
            return respond(req, Err(crate::web::FOREIGN.into()));
        }
        if !a.allows(&req) {
            return deny(req);
        }
        let size = req.content_len().unwrap_or(0) as usize;
        let reply = ota::update(&mut req, size, || stand_down(&dev)).and_then(|info| {
            json(&serde_json::json!({ "version": info.version, "built": info.built }))
        });
        // Written or not, the services stood down come back only with a restart.
        if dev.status.standing_down() {
            planned_restart(&dev.settings, &dev.status);
        }
        respond(req, reply)
    })?;
    Ok(())
}

/// How long the BMS reader and the notifier get to let go before an update.
const STAND_DOWN: Duration = Duration::from_secs(15);

/// Before an update is written: Bluetooth, MQTT and Telegram let go of
/// their connections and memory, so the image has room to come in even
/// through remote support (TLS to the server and the relay held at once).
fn stand_down(dev: &Device) {
    dev.status.stand_down();
    let until = Instant::now() + STAND_DOWN;
    dev.bms.stand_down(STAND_DOWN);
    while !dev.status.notifier_down() && Instant::now() < until {
        thread::sleep(Duration::from_millis(100));
    }
    log::info!("ota: services stood down");
}
