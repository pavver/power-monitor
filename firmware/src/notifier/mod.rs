//! Gathers what the device knows each second, the mains from the sensor
//! and the measurements, and hands it to what the build tells it to:
//! Home Assistant (`mqtt`) and Telegram (`telegram`). It runs whatever the
//! build has; a build with neither has no notifier, and the sensor's
//! notices go nowhere (sending to no one is not an error there).

use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Duration;

use power_core::message::Notice;
use power_core::power::{Kept, Line, PowerState};
use power_core::texts::Snapshot;

use crate::battery::{Bms, Source, BMS_MAX_AGE};
#[cfg(feature = "mqtt")]
use crate::mqtt::Ha;
use crate::settings::Settings;
#[cfg(feature = "mqtt")]
use crate::status::now_ms;
use crate::status::Status;
use crate::voltmeter::Voltmeter;

#[cfg(feature = "telegram")]
mod telegram;

const TICK: Duration = Duration::from_secs(1);

pub fn spawn(
    notices: Receiver<Notice>,
    settings: Arc<Settings>,
    status: Arc<Status>,
    bms: Bms,
    voltmeter: Voltmeter,
    #[cfg(inverter)] inverter: crate::inverter::Inverter,
    kept: Kept,
) -> anyhow::Result<()> {
    // TLS handshakes need a large stack.
    crate::tasks::spawn("notifier", 7 * 1024, move || {
        let mut notifier = Notifier::new(
            settings,
            status,
            bms,
            voltmeter,
            #[cfg(inverter)]
            inverter,
            kept,
        );
        loop {
            crate::watchdog::beat(crate::watchdog::Duty::Notifier);
            notifier.tick(&notices);
            std::thread::sleep(TICK);
        }
    })?;
    Ok(())
}

struct Notifier {
    settings: Arc<Settings>,
    status: Arc<Status>,
    bms: Bms,
    voltmeter: Voltmeter,
    #[cfg(inverter)]
    inverter: crate::inverter::Inverter,
    /// What the sensor said last; `None` until its first confirmed state.
    mains: Option<PowerState>,
    /// The same for the second input; `None` too while it is switched off.
    mains2: Option<PowerState>,
    /// How long the mains stayed as it was before its last change, if known.
    mains1_was_ms: Option<u64>,
    /// Starts as the address last announced, so only a new one is a change.
    ip: Option<String>,
    #[cfg(feature = "mqtt")]
    ha: Ha,
    #[cfg(feature = "telegram")]
    telegram: telegram::Messenger,
}

impl Notifier {
    fn new(
        settings: Arc<Settings>,
        status: Arc<Status>,
        bms: Bms,
        voltmeter: Voltmeter,
        #[cfg(inverter)] inverter: crate::inverter::Inverter,
        kept: Kept,
    ) -> Self {
        Self {
            ip: settings.last_ip(),
            #[cfg(feature = "telegram")]
            telegram: telegram::Messenger::new(settings.clone(), status.clone()),
            settings,
            status,
            bms,
            voltmeter,
            #[cfg(inverter)]
            inverter,
            mains: kept.mains,
            mains2: kept.mains2,
            mains1_was_ms: None,
            #[cfg(feature = "mqtt")]
            ha: Ha::default(),
        }
    }

    fn tick(&mut self, notices: &Receiver<Notice>) {
        if self.status.standing_down() {
            self.stand_down();
            return;
        }
        notices.try_iter().for_each(|notice| self.take(notice));
        self.measure();
    }

    /// An update is about to be written: Home Assistant and Telegram let
    /// go, once, and nothing more goes out.
    fn stand_down(&mut self) {
        if !self.status.notifier_down() {
            #[cfg(feature = "mqtt")]
            self.ha.stand_down(&self.status);
            #[cfg(feature = "telegram")]
            self.telegram.stand_down();
            self.status.set_notifier_down();
        }
    }

    fn take(&mut self, notice: Notice) {
        match notice {
            Notice::Power {
                line,
                state,
                lasted_ms,
            } => {
                if line == Line::Mains {
                    self.mains1_was_ms = lasted_ms;
                }
                *match line {
                    Line::Mains => &mut self.mains,
                    Line::Mains2 => &mut self.mains2,
                } = Some(state);
                #[cfg(feature = "telegram")]
                self.telegram.power_changed(line);
            }
            Notice::Address(ip) => self.ip = Some(ip),
        }
    }

    /// Everything measured now, to Home Assistant first (a Telegram request
    /// may take seconds) and then to Telegram.
    fn measure(&mut self) {
        let device = self
            .settings
            .with_messages(|messages| messages.device_name().to_string());
        let reading = self.bms.recent_reading(BMS_MAX_AGE);
        let ip = self.ip.clone();
        #[cfg(inverter)]
        let (inverter, yesterday) = (self.inverter.recent(), self.inverter.yesterday());
        #[cfg(not(inverter))]
        let (inverter, yesterday) = (None, None);
        let snap = Snapshot {
            device: &device,
            mains: self.mains,
            mains2: self.mains2.filter(|_| self.settings.mains2()),
            mains1_was_ms: self.mains1_was_ms,
            ip: ip.as_deref(),
            voltage_mv: self.voltmeter.battery_mv(),
            bms: reading.as_ref(),
            pack: self.settings.pack(),
            local: crate::clock::local(),
            inverter: inverter.as_ref(),
            yesterday,
        };
        #[cfg(feature = "mqtt")]
        self.ha.tick(&self.settings, &self.status, &snap, now_ms());
        #[cfg(feature = "telegram")]
        self.telegram.tick(&snap);
    }
}
