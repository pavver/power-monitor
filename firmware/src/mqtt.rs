//! Home Assistant over MQTT, driven from the notifier's tick: the client
//! runs in ESP-IDF's own task and only queues here, so a slow Telegram
//! request never holds it up and no thread of ours is added. The client's
//! callback only sets flags; everything else happens on the tick.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use esp_idf_svc::mqtt::client::{
    EspMqttClient, EventPayload, LwtConfiguration, MqttClientConfiguration, QoS,
};
use esp_idf_svc::sys::{esp_wifi_sta_get_ap_info, wifi_ap_record_t, ESP_OK};
use power_core::api;
use power_core::ha::{self, Device, Fitted, Pacer};
use power_core::settings::Mqtt;
use power_core::texts::Snapshot;

use crate::settings::Settings;
use crate::status::Status;

/// The client's task stack: measured on the board (see `tasks`).
pub const STACK: usize = 4 * 1024;
/// Bytes of messages waiting for the broker before the oldest are dropped.
const OUTBOX_LIMIT: usize = 8 * 1024;
const RETRY_MS: u64 = 30_000;
/// Announcements queued in one tick: about 2 KB, so a full set (19, near
/// 9 KB) goes out over a few seconds instead of overflowing the outbox.
const ANNOUNCE_PER_TICK: usize = 4;

#[derive(Default)]
pub struct Ha {
    link: Option<Link>,
    pacer: Pacer,
    /// The inverter's values, on their own topic.
    inverter_pacer: Pacer,
    /// What the announcements last sent were made from, to send them again
    /// when it changes.
    announced: Option<String>,
    /// The next announcement to send; `None` once all are out.
    announcing: Option<usize>,
    retry_at_ms: u64,
    /// Why the last start failed, shown until the next try.
    failed: String,
}

struct Link {
    settings: Mqtt,
    client: EspMqttClient<'static>,
    events: Arc<Events>,
}

/// Set by the client's callback.
#[derive(Default)]
struct Events {
    connected: AtomicBool,
    /// Connected since the last tick: announce everything again.
    fresh: AtomicBool,
}

impl Ha {
    pub fn tick(&mut self, settings: &Settings, status: &Status, snap: &Snapshot, now_ms: u64) {
        let id = hex(&crate::mac());
        let shown = self
            .run(&settings.mqtt(), status, &id, now_ms)
            .and_then(|host| {
                self.publish(settings, status, snap, &id, now_ms)?;
                Ok(host)
            });
        status.set_mqtt(match shown {
            Ok(host) => format!("підключено до {host}"),
            Err(state) => state,
        });
    }

    /// Keeps the client to what is wanted; the broker's host once it may
    /// publish, or what it is waiting for.
    fn run(
        &mut self,
        wanted: &Mqtt,
        status: &Status,
        id: &str,
        now_ms: u64,
    ) -> Result<String, String> {
        if !wanted.enabled {
            self.stop(Farewell::Say);
            return Err("вимкнено".into());
        }
        if !online(status) {
            // Gone with the network: nothing to say goodbye over, the
            // broker says "offline" for us (LWT).
            self.stop(Farewell::Skip);
            return Err("чекає Wi-Fi".into());
        }
        if self
            .link
            .as_ref()
            .is_some_and(|link| link.settings != *wanted)
        {
            self.stop(Farewell::Say);
        }
        self.open(wanted, id, now_ms)?;
        Ok(wanted.host().to_string())
    }

    /// Starts the client unless it runs, or the last start failed lately.
    fn open(&mut self, wanted: &Mqtt, id: &str, now_ms: u64) -> Result<(), String> {
        if self.link.is_some() {
            return Ok(());
        }
        if now_ms < self.retry_at_ms {
            return Err(self.failed.clone());
        }
        let link = connect(wanted, id).map_err(|error| {
            self.retry_at_ms = now_ms + RETRY_MS;
            self.failed = format!("помилка: {error}");
            self.failed.clone()
        })?;
        self.link = Some(link);
        Ok(())
    }

    /// Queues what changed: after a (re)connect "online" and everything again.
    fn publish(
        &mut self,
        settings: &Settings,
        status: &Status,
        snap: &Snapshot,
        id: &str,
        now_ms: u64,
    ) -> Result<(), String> {
        let Some(link) = self.link.as_mut() else {
            return Ok(());
        };
        if !link.events.connected.load(Ordering::Relaxed) {
            return Err(format!("підключається до {}…", link.settings.host()));
        }
        if link.events.fresh.swap(false, Ordering::Relaxed) {
            self.pacer.forget();
            self.inverter_pacer.forget();
            self.announced = None;
            send(&mut link.client, &ha::availability_topic(id), ha::ONLINE);
        }
        let (device, fitted) = announced(settings, status, snap, id);
        let made_from = format!("{device:?}{fitted:?}");
        if self.announced.as_ref() != Some(&made_from) {
            self.announced = Some(made_from);
            self.announcing = Some(0);
        }
        if let Some(next) = self.announcing {
            let batch = ha::discovery(&device, &fitted)
                .skip(next)
                .take(ANNOUNCE_PER_TICK);
            let mut sent = 0;
            for (topic, payload) in batch {
                send(&mut link.client, &topic, &payload);
                sent += 1;
            }
            self.announcing = (sent == ANNOUNCE_PER_TICK).then_some(next + sent);
            // The states wait for the entities that read them.
            return Ok(());
        }
        let state = ha::state(snap);
        if self.pacer.due(&state, now_ms) {
            send(&mut link.client, &ha::state_topic(id), &state.json);
        }
        if fitted.inverter_phases > 0 {
            let state = ha::inverter_state(snap.inverter);
            if self.inverter_pacer.due(&state, now_ms) {
                send(&mut link.client, &ha::inverter_topic(id), &state.json);
            }
        }
        Ok(())
    }

    /// Disconnects; when asked, first says "offline" (switched off is not
    /// "dropped off").
    /// Says "offline" and lets go of the broker for a firmware update.
    pub fn stand_down(&mut self, status: &Status) {
        self.stop(Farewell::Say);
        status.set_mqtt("зупинено на час оновлення");
    }

    fn stop(&mut self, farewell: Farewell) {
        if let Some(mut link) = self.link.take() {
            if farewell == Farewell::Say && link.events.connected.load(Ordering::Relaxed) {
                let id = hex(&crate::mac());
                // Blocking: the client is dropped right after.
                if let Err(error) = link.client.publish(
                    &ha::availability_topic(&id),
                    QoS::AtLeastOnce,
                    true,
                    ha::OFFLINE.as_bytes(),
                ) {
                    log::warn!("mqtt farewell: {error}");
                }
            }
        }
        self.announced = None;
        self.pacer.forget();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Farewell {
    Say,
    /// The network is gone: a blocking publish would wait on a dead socket.
    Skip,
}

/// The client runs only on the home network: not before the device has an
/// address (the notifier starts ahead of the network, and a client started
/// then reaches an uninitialised TCP stack and aborts: a boot loop), not
/// while the setup access point is open, and not once the station has lost
/// the router (asked of the driver: the page's link state learns of a drop
/// only on the next reconnect attempt).
fn online(status: &Status) -> bool {
    let mut ap = wifi_ap_record_t::default();
    // SAFETY: fills the record; fails unless the station is associated.
    let associated = unsafe { esp_wifi_sta_get_ap_info(&mut ap) } == ESP_OK;
    associated && !status.setup_ap_open() && matches!(status.link(), api::Link::Connected { .. })
}

fn connect(settings: &Mqtt, id: &str) -> Result<Link, String> {
    let availability = ha::availability_topic(id);
    let client_id = format!("power_monitor_{id}");
    let login = |value: &str| (!settings.user().is_empty()).then_some(value.to_string());
    let (user, password) = (login(settings.user()), login(settings.password()));
    let config = MqttClientConfiguration {
        client_id: Some(&client_id),
        username: user.as_deref(),
        password: password.as_deref(),
        lwt: Some(LwtConfiguration {
            topic: &availability,
            payload: ha::OFFLINE.as_bytes(),
            qos: QoS::AtLeastOnce,
            retain: true,
        }),
        keep_alive_interval: Some(Duration::from_secs(30)),
        reconnect_timeout: Some(Duration::from_secs(10)),
        task_stack: STACK,
        outbox_limit: Some(OUTBOX_LIMIT),
        ..Default::default()
    };
    let events = Arc::new(Events::default());
    let seen = events.clone();
    let client = EspMqttClient::new_cb(&settings.url(), &config, move |event| {
        match event.payload() {
            EventPayload::Connected(_) => {
                seen.connected.store(true, Ordering::Relaxed);
                seen.fresh.store(true, Ordering::Relaxed);
            }
            EventPayload::Disconnected => seen.connected.store(false, Ordering::Relaxed),
            _ => {}
        }
    })
    .map_err(|error| error.to_string())?;
    Ok(Link {
        settings: settings.clone(),
        client,
        events,
    })
}

/// What the announcements are made from.
fn announced<'a>(
    settings: &Settings,
    status: &'a Status,
    snap: &Snapshot<'a>,
    id: &'a str,
) -> (Device<'a>, Fitted) {
    let device = Device {
        id,
        name: snap.device,
        version: &status.firmware().version,
        url: settings.last_ip().map(|ip| format!("http://{ip}/")),
    };
    #[cfg(inverter)]
    let inverter_phases = crate::inverter::phases(settings);
    #[cfg(not(inverter))]
    let inverter_phases = 0;
    let divider = settings.divider().is_some();
    let charge = crate::battery::chosen(settings)
        || inverter_phases > 0
        || (divider && settings.pack().is_some());
    let fitted = Fitted {
        mains2: settings.mains2(),
        divider,
        charge,
        inverter_phases,
    };
    (device, fitted)
}

/// Queued, not sent here; retained, so Home Assistant has it after a restart.
fn send(client: &mut EspMqttClient<'static>, topic: &str, payload: &str) {
    if let Err(error) = client.enqueue(topic, QoS::AtMostOnce, true, payload.as_bytes()) {
        log::warn!("mqtt {topic}: {error}");
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
