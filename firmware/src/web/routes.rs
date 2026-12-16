//! The JSON API, in groups by what the page sets up.

mod texts;
pub(super) use texts::texts;

use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use embedded_svc::http::{Headers, Method};
use esp_idf_svc::http::server::EspHttpServer;
use power_core::api::Link;
use power_core::auth::{expired_cookie, NewPassword, PasswordHash};
use power_core::form;
use power_core::pack::Pack;
use power_core::power::Line;
use power_core::remote::RemoteSettings;
use power_core::settings::{Battery, Bot, Divider, WifiCredentials};

use super::{
    accept, deny, get, get_relayed, json, json_text, login, planned_restart, post, post_text,
    read_body, respond, restart_soon, token, Answer, Auth, MAX_FORM,
};
use crate::bms::Bms;
use crate::network::Command;
use crate::notifier::BMS_MAX_AGE;
use crate::ota;
use crate::random;
use crate::remote::Remote;
use crate::settings::Settings;
use crate::status::Status;
use crate::telegram;
use crate::voltmeter::Voltmeter;

pub(super) type Server = EspHttpServer<'static>;

/// What the handlers work with.
pub(super) struct Device {
    pub settings: Arc<Settings>,
    pub status: Arc<Status>,
    pub network: Sender<Command>,
    pub bms: Bms,
    pub voltmeter: Voltmeter,
    pub remote: Remote,
}

impl Device {
    /// Sends the test message to `bot`, with the battery and status as it is now.
    fn send_test(&self, bot: &Bot) -> Result<(), String> {
        let status_tpl = self
            .settings
            .template(power_core::texts::STATUS_TEMPLATE)
            .unwrap_or_default();
        let v = current_values(self);
        let mut status_rendered = String::new();
        let _ = autotext::template::render_with(
            &status_tpl,
            &v.as_slice(),
            &*self.settings,
            &mut status_rendered,
        );
        let text = format!("🔔 Тестове повідомлення\n\n{status_rendered}");
        telegram::send(bot, &text).map(|_| ())
    }
}

/// Wi-Fi and the state the page shows.
pub(super) fn setup(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    // Asked every 2 s while the panel is open: serialized once, not read
    // back into a tree to add to it.
    get(server, auth, "/api/state", move || {
        let body = dev.status.state_json(&dev.settings, &dev.remote.view());
        Ok(Answer { body, cookie: None })
    })?;

    let dev = d.clone();
    get(server, auth, "/api/networks", move || {
        let _ = dev.network.send(Command::Scan);
        json(&dev.status.networks())
    })?;

    let dev = d.clone();
    post(server, auth, "/api/setup/close", move |_| {
        dev.network
            .send(Command::CloseSetup)
            .map_err(|e| e.to_string())?;
        json(&"closing")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/wifi", move |body| {
        let credentials = WifiCredentials::from_form(body).map_err(|e| e.to_string())?;
        // Set before replying, so the page never mistakes the previous
        // attempt's result for this one's.
        dev.status.set_link(Link::Connecting {
            ssid: credentials.ssid().to_string(),
        });
        dev.network
            .send(Command::Connect(credentials))
            .map_err(|e| e.to_string())?;
        json(&"connecting")
    })?;

    let dev = d.clone();
    // For building it into a new image; only through remote support.
    get_relayed(server, auth, "/api/wifi/saved", move || {
        let saved = dev.settings.wifi();
        json(&serde_json::json!({
            "ssid": saved.as_ref().map(WifiCredentials::ssid),
            "password": saved.as_ref().map(WifiCredentials::password),
        }))
    })
}

/// The bot and the message texts.
pub(super) fn bot(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    bot_lookup(server, auth)?;
    bot_settings(server, auth, d)?;
    messages(server, auth, d)
}

/// What a token can see, before anything is saved.
fn bot_lookup(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    post(server, auth, "/api/bot/check", |body| {
        let username = telegram::bot_username(&token(body)?)?;
        json(&serde_json::json!({ "username": username }))
    })?;
    post(server, auth, "/api/bot/chats", |body| {
        json(&telegram::chats(&token(body)?)?)
    })
}

fn bot_settings(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    post(server, auth, "/api/bot", move |body| {
        let bot = Bot::from_form(body).map_err(|e| e.to_string())?;
        // Checked without a message: the status the notifier sends next is the first one.
        telegram::check(&bot)?;
        dev.settings.save_bot(bot).map_err(|e| e.to_string())?;
        json(&"saved")
    })?;
    let dev = d.clone();
    post(server, auth, "/api/bot/forget", move |_| {
        dev.settings.forget_bot().map_err(|e| e.to_string())?;
        json(&"forgotten")
    })
}

/// The texts' fields, and a test message with them.
fn messages(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    // `?field=<key>`, and the text as it is.
    post_text(server, auth, "/api/messages", move |query, text| {
        saved(dev.settings.save_message_field(query, text))?;
        json(&"saved")
    })?;
    let dev = d.clone();
    post(server, auth, "/api/test", move |_| {
        let bot = dev.settings.bot().ok_or("Спершу налаштуйте бота.")?;
        dev.send_test(&bot)?;
        json(&"sent")
    })
}

/// A settings change: storing it may fail, and so may the change itself.
fn saved<E1: ToString, E2: ToString>(result: Result<Result<(), E2>, E1>) -> Result<(), String> {
    result
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// The BMS and the voltage divider.
pub(super) fn battery(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    bms(server, auth, d)?;
    divider(server, auth, d)
}

/// The JK BMS over Bluetooth.
fn bms(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    // Asking for the values is what keeps the BMS link up: the battery
    // screen polls this while it is open.
    let dev = d.clone();
    get(server, auth, "/api/bms", move || json(&dev.bms.view()))?;

    let dev = d.clone();
    post(server, auth, "/api/bms/scan", move |_| {
        if dev.bms.scan() {
            return json(&"scanning");
        }
        // Bluetooth was not started at start-up: start again with it.
        dev.settings
            .ask_bluetooth_once()
            .map_err(|e| e.to_string())?;
        planned_restart(&dev.settings, &dev.status);
        json(&"restarting")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms", move |body| {
        let battery = Battery::from_form(body).map_err(|e| e.to_string())?;
        dev.settings
            .save_battery(Some(battery))
            .map_err(|e| e.to_string())?;
        dev.bms.forget();
        json(&"saved")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/bms/forget", move |_| {
        dev.settings.save_battery(None).map_err(|e| e.to_string())?;
        dev.bms.forget();
        json(&"forgotten")
    })
}

/// The battery voltage through the divider, and the pack it is read as.
fn divider(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/divider", move || {
        // `noisy`: the pin wanders, as it does with no divider fitted.
        let pin = dev.voltmeter.pin();
        let noisy = pin.is_some_and(|pin| pin.steady_mv().is_none());
        let spread_mv = pin.map(|pin| pin.spread_mv);
        let voltage_mv = dev.voltmeter.battery_mv();
        let pack = dev.settings.pack();
        let soc = pack.zip(voltage_mv).map(|(pack, mv)| pack.soc(mv));
        let table = pack.map(|pack| pack.table());
        json(&serde_json::json!({
            "divider": dev.settings.divider(), "voltage_mv": voltage_mv, "noisy": noisy, "spread_mv": spread_mv,
            "pack": pack, "soc": soc, "table": table,
        }))
    })?;

    // Both fields empty: no divider fitted. An empty `chemistry`: no pack.
    let dev = d.clone();
    post(server, auth, "/api/divider", move |body| {
        let divider = Divider::from_page(body).map_err(|e| e.to_string())?;
        let pack = Pack::from_form(body).map_err(|e| e.to_string())?;
        dev.settings
            .save_divider(divider)
            .map_err(|e| e.to_string())?;
        dev.settings.save_pack(pack).map_err(|e| e.to_string())?;
        json(&"saved")
    })
}

/// Input 2: watched or not. The sensor reads it at start, so the device
/// restarts to take it, keeping the power states it sees now.
pub(super) fn mains2(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    post(server, auth, "/api/mains2", move |body| {
        dev.settings
            .save_mains2(power_core::settings::mains2::from_form(body))
            .map_err(|e| e.to_string())?;
        planned_restart(&dev.settings, &dev.status);
        json(&"restarting")
    })
}

/// Remote support.
pub(super) fn remote(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    post(server, auth, "/api/remote", move |body| {
        let settings = RemoteSettings::from_form(body).map_err(|e| e.to_string())?;
        dev.settings
            .save_remote(settings)
            .map_err(|e| e.to_string())?;
        dev.remote.reconfigure();
        json(&"saved")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/remote/connect", move |_| {
        dev.remote.connect_now();
        json(&"connecting")
    })?;

    let dev = d.clone();
    post(server, auth, "/api/remote/end", move |_| {
        dev.remote.end();
        json(&"ended")
    })
}

/// Login, the page password, the firmware and the reset.
pub(super) fn access(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    sessions(server, auth)?;
    password(server, auth)?;
    firmware(server, auth, d)
}

/// Logging in and out of the panel.
fn sessions(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    let a = auth.clone();
    server.fn_handler::<anyhow::Error, _>("/api/login", Method::Post, move |mut req| {
        let reply = read_body(&mut req, MAX_FORM).and_then(|body| login(&a, &body));
        respond(req, reply)
    })?;

    let a = auth.clone();
    server.fn_handler::<anyhow::Error, _>("/api/logout", Method::Post, move |req| {
        a.sessions.lock().unwrap().close(req.header("Cookie"));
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
        a.sessions.lock().unwrap().close_all();
        Ok(Answer {
            body: json_text(&"saved"),
            cookie: Some(a.open_session()),
        })
    })?;

    let a = auth.clone();
    post(server, auth, "/api/password/off", move |_| {
        a.settings.save_password(None).map_err(|e| e.to_string())?;
        a.sessions.lock().unwrap().close_all();
        json(&"off")
    })
}

/// Starting over: a factory reset, or a firmware update.
fn firmware(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    post(server, auth, "/api/factory-reset", move |_| {
        dev.settings.factory_reset().map_err(|e| e.to_string())?;
        restart_soon();
        json(&"reset")
    })?;

    let (a, dev) = (auth.clone(), d.clone());
    server.fn_handler::<anyhow::Error, _>("/api/ota", Method::Post, move |mut req| {
        if !a.allows(req.header("Cookie")) {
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

/// Time zone and wall-clock time.
pub(super) fn clock(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/clock", move || {
        let tz = dev.settings.time_zone();
        let local = crate::clock::local();
        let time = local.as_ref().map(power_core::clock::Local::time);
        let date = local.as_ref().map(power_core::clock::Local::date);
        json(&serde_json::json!({
            "tz": tz.as_str(),
            "time": time,
            "date": date,
        }))
    })?;

    let dev = d.clone();
    post(server, auth, "/api/clock", move |body| {
        let fields;
        let text = if body.starts_with("tz=") {
            fields = form::parse(body);
            form::field(&fields, "tz")
        } else {
            body
        };
        let tz = power_core::clock::TimeZone::parse(text).map_err(|e| e.to_string())?;
        dev.settings
            .save_time_zone(tz.clone())
            .map_err(|e| e.to_string())?;
        crate::clock::apply(&tz);
        json(&"saved")
    })
}

/// The values templates see right now, as the notifier sees them.
fn current_values(dev: &Device) -> power_core::texts::Values {
    let device_name = dev.settings.with_messages(|m| m.device_name().to_string());
    let last_ip = dev.settings.last_ip();
    let bms_reading = if dev.settings.battery().is_some() {
        dev.bms.recent_reading(BMS_MAX_AGE)
    } else {
        None
    };
    let snap = power_core::texts::Snapshot {
        device: &device_name,
        mains: dev.status.power(Line::Mains),
        mains2: dev
            .status
            .power(Line::Mains2)
            .filter(|_| dev.settings.mains2()),
        mains1_was_ms: dev.status.mains1_was(),
        ip: last_ip.as_deref(),
        voltage_mv: dev.voltmeter.battery_mv(),
        bms: bms_reading.as_ref(),
        pack: dev.settings.pack(),
        local: crate::clock::local(),
    };
    power_core::texts::values(&snap)
}
