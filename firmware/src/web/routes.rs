//! The JSON API, in groups by what the page sets up.

mod access;
mod battery;
#[cfg(feature = "texts")]
mod texts;
pub(super) use access::access;
pub(super) use battery::battery;

/// The inverter's screen: its last reading and how the line goes.
#[cfg(inverter)]
pub(super) fn inverter(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    let dev = d.clone();
    get(server, auth, "/api/inverter", move || {
        json(&dev.inverter.view())
    })
}
#[cfg(feature = "texts")]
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
#[cfg(feature = "texts")]
use power_core::power::Line;
#[cfg(feature = "remote")]
use power_core::remote::RemoteSettings;
#[cfg(bms)]
use power_core::settings::Battery;
#[cfg(feature = "telegram")]
use power_core::settings::Bot;
use power_core::settings::{Divider, WifiCredentials};

use super::{
    deny, get, json, json_text, login, planned_restart, post, post_text, read_body, respond,
    restart_soon, Answer, Auth, MAX_FORM,
};
#[cfg(feature = "texts")]
use crate::battery::BMS_MAX_AGE;
use crate::battery::{Bms, Source};
use crate::network::Command;
use crate::ota;
use crate::random;
#[cfg(feature = "remote")]
use crate::remote::Remote;
use crate::settings::Settings;
use crate::status::Status;
#[cfg(feature = "telegram")]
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
    #[cfg(inverter)]
    pub inverter: crate::inverter::Inverter,
    #[cfg(feature = "remote")]
    pub remote: Remote,
}

impl Device {
    /// Remote support as the page shows it; null in a build without it.
    fn remote_view(&self) -> serde_json::Value {
        #[cfg(feature = "remote")]
        return self.remote.view();
        #[cfg(not(feature = "remote"))]
        serde_json::Value::Null
    }

    /// Sends the test message to `bot`, with the battery and status as it is now.
    #[cfg(feature = "telegram")]
    fn send_test(&self, bot: &Bot) -> Result<(), String> {
        let status_tpl = self
            .settings
            .template(power_core::texts::STATUS_TEMPLATE)
            .unwrap_or_default();
        let v = current_values(self);
        let mut status_rendered = String::new();
        autotext::template::render_with(
            &status_tpl,
            &v.as_slice(),
            &*self.settings,
            &mut power_core::telegram::Fitting::new(&mut status_rendered),
        )
        .map_err(|e| format!("{e:?}"))?;
        let text = format!("🔔 Тестове повідомлення\n\n{status_rendered}");
        let text = power_core::telegram::fit_text(&text).unwrap_or(text);
        telegram::send(bot, &text).map(|_| ())
    }
}

/// Wi-Fi and the state the page shows.
pub(super) fn setup(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    // Asked every 2 s while the panel is open: serialized once, not read
    // back into a tree to add to it.
    get(server, auth, "/api/state", move || {
        let body = dev.status.state_json(&dev.settings, &dev.remote_view());
        Ok(Answer { body, cookie: None })
    })?;

    let dev = d.clone();
    get(server, auth, "/api/networks", move || {
        if let Err(error) = dev.network.send(Command::Scan) {
            log::warn!("networks: asking for a scan: {error}");
        }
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
    super::accept_seeing(
        server,
        auth,
        "/api/wifi",
        super::MAX_FORM,
        move |_, body, via_relay| {
            let credentials = WifiCredentials::from_form(body).map_err(|e| e.to_string())?;
            // Set before replying, so the page never mistakes the previous
            // attempt's result for this one's.
            dev.status.set_link(Link::Connecting {
                ssid: credentials.ssid().to_string(),
            });
            dev.network
                .send(connect_command(credentials, via_relay))
                .map_err(|e| e.to_string())?;
            json(&"connecting")
        },
    )
}

/// Joining a chosen network: on trial when chosen over remote support,
/// where a network that does not lead back to the server would strand
/// the device (power_core::remote::trial).
fn connect_command(credentials: WifiCredentials, via_relay: bool) -> Command {
    #[cfg(feature = "remote")]
    if via_relay {
        return Command::TryNetwork(credentials);
    }
    // No remote support in this build: nothing is relayed.
    #[cfg(not(feature = "remote"))]
    let _ = via_relay;
    Command::Connect(credentials)
}

/// The saved Wi-Fi, for building it into a new image; only through remote
/// support.
#[cfg(feature = "remote")]
pub(super) fn saved_wifi(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    let dev = d.clone();
    super::get_relayed(server, auth, "/api/wifi/saved", move || {
        let saved = dev.settings.wifi();
        json(&serde_json::json!({
            "ssid": saved.as_ref().map(WifiCredentials::ssid),
            "password": saved.as_ref().map(WifiCredentials::password),
        }))
    })
}

/// The bot, and a test message through it.
#[cfg(feature = "telegram")]
pub(super) fn bot(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    bot_lookup(server, auth)?;
    bot_settings(server, auth, d)?;
    test_message(server, auth, d)
}

/// What a token can see, before anything is saved.
#[cfg(feature = "telegram")]
fn bot_lookup(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    post(server, auth, "/api/bot/check", |body| {
        let username = telegram::bot_username(&super::token(body)?)?;
        json(&serde_json::json!({ "username": username }))
    })?;
    post(server, auth, "/api/bot/chats", |body| {
        json(&telegram::chats(&super::token(body)?)?)
    })
}

#[cfg(feature = "telegram")]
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

/// The texts' fields: the device's name.
pub(super) fn messages(
    server: &mut Server,
    auth: &Arc<Auth>,
    d: &Arc<Device>,
) -> anyhow::Result<()> {
    let dev = d.clone();
    // `?field=<key>`, and the text as it is.
    post_text(server, auth, "/api/messages", move |query, text| {
        saved(dev.settings.save_message_field(query, text))?;
        json(&"saved")
    })
}

/// A test message with the status as it is now.
#[cfg(feature = "telegram")]
fn test_message(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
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
#[cfg(feature = "remote")]
pub(super) fn remote(server: &mut Server, auth: &Arc<Auth>, d: &Arc<Device>) -> anyhow::Result<()> {
    let dev = d.clone();
    super::accept_seeing(
        server,
        auth,
        "/api/remote",
        MAX_FORM,
        move |_, body, via_relay| {
            use power_core::remote::trial::{relayed_change, RelayedChange};
            let settings = RemoteSettings::from_form(body).map_err(|e| e.to_string())?;
            if via_relay {
                match relayed_change(&dev.settings.remote(), &settings) {
                    RelayedChange::Refuse(why) => return Err(why.into()),
                    RelayedChange::Trial => {
                        dev.remote.try_server(settings);
                        return json(&"trial");
                    }
                    RelayedChange::Keep => {}
                }
            }
            dev.settings
                .save_remote(settings)
                .map_err(|e| e.to_string())?;
            dev.remote.reconfigure();
            json(&"saved")
        },
    )?;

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

/// The resource monitor: memory, tasks, flash, the last crash.
pub(super) fn system(server: &mut Server, auth: &Arc<Auth>) -> anyhow::Result<()> {
    get(server, auth, "/api/system", || json(&crate::system::view()))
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
#[cfg(feature = "texts")]
fn current_values(dev: &Device) -> power_core::texts::Values {
    let device_name = dev.settings.with_messages(|m| m.device_name().to_string());
    let last_ip = dev.settings.last_ip();
    let bms_reading = dev.bms.recent_reading(BMS_MAX_AGE);
    #[cfg(inverter)]
    let (inverter, yesterday) = (dev.inverter.recent(), dev.inverter.yesterday());
    #[cfg(not(inverter))]
    let (inverter, yesterday) = (None, None);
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
        inverter: inverter.as_ref(),
        yesterday,
    };
    power_core::texts::values(&snap)
}
