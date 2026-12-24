//! Live values shown on the page. Each field has exactly one writer thread:
//! power — sensor; link, setup_ap, networks — network; telegram, mqtt, pending — notifier.
//! The firmware description is fixed at start-up.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use power_core::api::{self, Firmware, Link, Mains2, Network, Power, SetupAp};
use power_core::power::{Line, PowerState};

use crate::locks::held;
use crate::settings::Settings;
use crate::startup::Startup;

/// Milliseconds since boot.
pub fn now_ms() -> u64 {
    // SAFETY: esp_timer is started by ESP-IDF before `main`.
    let micros = unsafe { esp_idf_svc::sys::esp_timer_get_time() };
    micros as u64 / 1_000
}

/// A confirmed state and when it began, if that was seen.
type Seen = (PowerState, Option<u64>);

#[derive(Default)]
pub struct Status {
    /// Each line's state and when it began, if that was seen.
    power: Mutex<Option<Seen>>,
    power2: Mutex<Option<Seen>>,
    /// How long the mains stayed as it was before its last change, if known.
    mains1_was: Mutex<Option<u64>>,
    /// The second input's own reading (`Lines::input2`), for the page only.
    input2: Mutex<Option<PowerState>>,
    link: Mutex<Link>,
    setup_ap: Mutex<Option<SetupAp>>,
    networks: Mutex<Vec<Network>>,
    telegram: Mutex<String>,
    mqtt: Mutex<String>,
    pending: AtomicUsize,
    firmware: Firmware,
    startup: Startup,
    /// A firmware update is about to be written: the services let go of
    /// their connections and memory, and the device restarts after it.
    standing_down: AtomicBool,
    /// The notifier has stopped Telegram and MQTT for it.
    notifier_down: AtomicBool,
    /// When the support server last answered.
    #[cfg(feature = "remote")]
    server_contact_ms: Mutex<Option<u64>>,
}

impl Status {
    pub fn new(firmware: Firmware) -> Self {
        Self {
            firmware,
            ..Default::default()
        }
    }

    /// `None`: not known, as for the second input switched off.
    pub fn set_power(&self, line: Line, seen: Option<Seen>) {
        *held(self.slot(line)) = seen;
    }

    /// Only the mains' is kept: the templates have no such value for the
    /// second input.
    pub fn set_lasted(&self, line: Line, lasted_ms: Option<u64>) {
        if line == Line::Mains {
            *held(&self.mains1_was) = lasted_ms;
        }
    }

    #[cfg(feature = "texts")]
    pub fn mains1_was(&self) -> Option<u64> {
        *held(&self.mains1_was)
    }

    pub fn set_input2(&self, reading: Option<PowerState>) {
        *held(&self.input2) = reading;
    }

    fn slot(&self, line: Line) -> &Mutex<Option<Seen>> {
        match line {
            Line::Mains => &self.power,
            Line::Mains2 => &self.power2,
        }
    }

    pub fn set_link(&self, link: Link) {
        if matches!(link, Link::Connected { .. }) {
            self.startup.done(power_core::startup::Step::Wifi);
        }
        *held(&self.link) = link;
    }

    /// Asks the services to stand down for a firmware update. There is no
    /// way back but the restart that follows the update, written or not.
    pub fn stand_down(&self) {
        self.standing_down.store(true, Ordering::SeqCst);
    }

    pub fn standing_down(&self) -> bool {
        self.standing_down.load(Ordering::SeqCst)
    }

    /// The notifier's answer: nothing more goes out until the restart.
    #[cfg(notifier)]
    pub fn set_notifier_down(&self) {
        self.notifier_down.store(true, Ordering::SeqCst);
    }

    /// A build with no notifier has none to wait for.
    pub fn notifier_down(&self) -> bool {
        !cfg!(notifier) || self.notifier_down.load(Ordering::SeqCst)
    }

    pub fn startup(&self) -> &Startup {
        &self.startup
    }

    pub fn link(&self) -> Link {
        held(&self.link).clone()
    }

    /// The support server answered just now.
    #[cfg(feature = "remote")]
    pub fn server_answered(&self) {
        *held(&self.server_contact_ms) = Some(now_ms());
    }

    /// When the support server last answered, if it has.
    #[cfg(feature = "remote")]
    pub fn server_contact_ms(&self) -> Option<u64> {
        *held(&self.server_contact_ms)
    }

    pub fn set_setup_ap(&self, setup_ap: Option<SetupAp>) {
        *held(&self.setup_ap) = setup_ap;
    }

    /// Whether the setup access point is open.
    pub fn setup_ap_open(&self) -> bool {
        held(&self.setup_ap).is_some()
    }

    pub fn set_networks(&self, networks: Vec<Network>) {
        *held(&self.networks) = networks;
    }

    pub fn networks(&self) -> Vec<Network> {
        held(&self.networks).clone()
    }

    pub fn power(&self, line: Line) -> Option<PowerState> {
        held(self.slot(line)).map(|(state, _)| state)
    }

    fn power_shown(&self, line: Line) -> Option<Power> {
        let seen = *held(self.slot(line));
        seen.map(|(state, since)| {
            Power::new(state, since.map(|since| now_ms().saturating_sub(since)))
        })
    }

    #[cfg(feature = "telegram")]
    pub fn set_telegram(&self, text: impl Into<String>) {
        *held(&self.telegram) = text.into();
    }

    #[cfg(feature = "mqtt")]
    pub fn set_mqtt(&self, text: impl Into<String>) {
        *held(&self.mqtt) = text.into();
    }

    pub fn mqtt(&self) -> String {
        held(&self.mqtt).clone()
    }

    #[cfg(feature = "mqtt")]
    pub fn firmware(&self) -> &Firmware {
        &self.firmware
    }

    #[cfg(feature = "telegram")]
    pub fn set_pending(&self, count: usize) {
        self.pending.store(count, Ordering::Relaxed);
    }

    /// The page state as JSON, written in one go.
    pub fn state_json(&self, settings: &Settings, remote: &serde_json::Value) -> String {
        let bot = settings.bot();
        let link = self.link();
        let telegram = held(&self.telegram).clone();
        let mqtt = self.mqtt();
        let power = self.power_shown(Line::Mains);
        let setup_ap = held(&self.setup_ap).clone();
        // Asked before the texts are locked: no other lock is taken under it.
        let (stage, password_set) = (settings.stage(), settings.password().is_some());
        let bot_built_in = settings.bot_built_in();
        settings.with_messages(|messages| {
            let state = api::State {
                stage,
                power,
                mains2: settings.mains2().then(|| Mains2 {
                    power: self.power_shown(Line::Mains2),
                    input: held(&self.input2).map(|reading| reading == PowerState::Present),
                }),
                link: &link,
                setup_ap: setup_ap.as_ref(),
                telegram: &telegram,
                mqtt: &mqtt,
                pending: self.pending.load(Ordering::Relaxed),
                chat_id: bot.as_ref().map(|b| b.destination().chat_id),
                thread_id: bot.as_ref().and_then(|b| b.destination().thread_id),
                bot_built_in,
                messages,
                firmware: &self.firmware,
                password_set,
                remote,
                features: &crate::features(),
            };
            serde_json::to_string(&state).unwrap_or_else(|error| {
                log::error!("status: the state did not serialize: {error}");
                String::new()
            })
        })
    }
}
