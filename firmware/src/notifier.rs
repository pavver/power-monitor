//! Keeps the live status message in the chat and sends the automations'
//! messages: ticks once a second, waits for Wi-Fi and the bot, retries
//! failed sends.

use power_core::startup::Step as Starting;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Duration;

use autotext::automation::{Action, Automation, Engine, LocalTime, Now};
use autotext::status::{Status as LiveStatus, StatusConfig, Step};
use autotext::template::render_with;
use power_core::api::Link;
use power_core::message::Notice;
use power_core::outbox::Outbox;
use power_core::power::{Kept, Line, PowerState};
use power_core::settings::Bot;
use power_core::telegram::Outcome;
use power_core::texts::{self, Values};

use crate::bms::Bms;
#[cfg(feature = "mqtt")]
use crate::mqtt::Ha;
use crate::settings::Settings;
use crate::status::{now_ms, Status};
use crate::telegram;
use crate::voltmeter::Voltmeter;

const RETRY_MS: u64 = 15_000;
const TICK: Duration = Duration::from_secs(1);
const OUTBOX_CAPACITY: usize = 8;
/// Battery values this old still go into a message. The BMS streams them
/// every second while connected; older ones mean the link is down.
pub const BMS_MAX_AGE: Duration = Duration::from_secs(60);

/// Writes the status message's text.
type Render<'a> = dyn Fn(&mut dyn fmt::Write) -> fmt::Result + 'a;

pub fn spawn(
    notices: Receiver<Notice>,
    settings: Arc<Settings>,
    status: Arc<Status>,
    bms: Bms,
    voltmeter: Voltmeter,
    kept: Kept,
) -> anyhow::Result<()> {
    // TLS handshakes need a large stack.
    crate::tasks::spawn("notifier", 7 * 1024, move || {
        let mut notifier = Notifier::new(settings, status, bms, voltmeter, kept);
        loop {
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
    /// What the sensor said last; `None` until its first confirmed state.
    mains: Option<PowerState>,
    /// The same for the second input; `None` too while it is switched off.
    mains2: Option<PowerState>,
    /// How long the mains stayed as it was before its last change, if known.
    mains1_was_ms: Option<u64>,
    /// Starts as the address last announced, so only a new one is a change.
    ip: Option<String>,
    engine: Engine,
    /// The automations' generation the engine was made for.
    generation: Option<u32>,
    outbox: Outbox<String>,
    live: LiveStatus,
    /// Messages counted as sent when the status last went out: any more
    /// (a test, an automation) and it is no longer the bottom one.
    seen_sent: u32,
    retry_at_ms: u64,
    /// The panel says "waiting for Wi-Fi".
    waiting: bool,
    #[cfg(feature = "mqtt")]
    ha: Ha,
}

impl Notifier {
    fn new(
        settings: Arc<Settings>,
        status: Arc<Status>,
        bms: Bms,
        voltmeter: Voltmeter,
        kept: Kept,
    ) -> Self {
        Self {
            live: LiveStatus::new(settings.live()),
            ip: settings.last_ip(),
            settings,
            status,
            bms,
            voltmeter,
            mains: kept.mains,
            mains2: kept.mains2,
            mains1_was_ms: None,
            engine: Engine::default(),
            generation: None,
            outbox: Outbox::new(OUTBOX_CAPACITY),
            seen_sent: telegram::sent_count(),
            retry_at_ms: 0,
            waiting: false,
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
        // Taken once: the two passes of a streamed request render the same text.
        let values = self.measure();
        let values = values.as_slice();
        let turn = self.status.startup().turn();
        if turn < Starting::Telegram {
            // The first message waits for the battery's values, and its TLS
            // for the other connections to be set up.
            self.status.set_telegram(starting(turn));
            self.waiting = true;
            return;
        }
        self.run_automations(&values);
        if telegram::sent_count() != self.seen_sent {
            self.live.other_sent();
            self.seen_sent = telegram::sent_count();
        }
        self.status.set_pending(self.outbox.len());
        let Some(bot) = self.ready() else { return };
        if let Err(error) = self.send_next(&bot, &values) {
            self.failed(&bot, &error);
        }
    }

    /// An update is about to be written: Home Assistant and Telegram let
    /// go, once, and nothing more goes out.
    fn stand_down(&mut self) {
        if !self.status.notifier_down() {
            #[cfg(feature = "mqtt")]
            self.ha.stand_down(&self.status);
            self.status.set_telegram("зупинено на час оновлення");
            self.status.set_notifier_down();
        }
    }

    /// A waiting message first, else the live status.
    fn send_next(&mut self, bot: &Bot, values: &[(&str, Option<&str>)]) -> Result<(), String> {
        match self.outbox.next().cloned() {
            Some(message) => self.send_queued(bot, &message),
            None if self.mains.is_some() => self.update_status(bot, values),
            // No status before the sensor has said whether there is power.
            None => Ok(()),
        }
    }

    /// A send failed: the bot follows a moved chat at once, else tries again later.
    fn failed(&mut self, bot: &Bot, error: &str) {
        if let Some(chat) = power_core::telegram::moved_chat(error) {
            self.follow(bot, chat);
            return;
        }
        log::warn!("telegram: {error}");
        self.status.set_telegram(format!("помилка: {error}"));
        self.retry_at_ms = now_ms() + RETRY_MS;
    }

    /// The group became a supergroup: the bot writes there from now on,
    /// starting with the next tick.
    fn follow(&mut self, bot: &Bot, chat: i64) {
        log::info!("telegram: the chat moved to {chat}");
        match self.settings.save_bot(bot.moved_to(chat)) {
            Ok(()) => self
                .status
                .set_telegram(format!("група стала супергрупою, тепер чат {chat}")),
            Err(error) => {
                log::warn!("telegram: keeping the new chat: {error}");
                self.status.set_telegram(format!("помилка: {error}"));
                self.retry_at_ms = now_ms() + RETRY_MS;
            }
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
                if self
                    .settings
                    .status_config()
                    .important
                    .iter()
                    .any(|name| name == line.name())
                {
                    self.live.important_changed();
                }
            }
            Notice::Address(ip) => self.ip = Some(ip),
        }
    }

    /// Everything measured now: sent to Home Assistant (first: a Telegram
    /// request later in the tick may take seconds) and turned into the
    /// templates' values.
    fn measure(&mut self) -> Values {
        let device = self
            .settings
            .with_messages(|messages| messages.device_name().to_string());
        let reading = self
            .settings
            .battery()
            .and_then(|_| self.bms.recent_reading(BMS_MAX_AGE));
        let ip = self.ip.clone();
        let snap = texts::Snapshot {
            device: &device,
            mains: self.mains,
            mains2: self.mains2.filter(|_| self.settings.mains2()),
            mains1_was_ms: self.mains1_was_ms,
            ip: ip.as_deref(),
            voltage_mv: self.voltmeter.battery_mv(),
            bms: reading.as_ref(),
            pack: self.settings.pack(),
            local: crate::clock::local(),
        };
        #[cfg(feature = "mqtt")]
        self.ha.tick(&self.settings, &self.status, &snap, now_ms());
        texts::values(&snap)
    }

    fn run_automations(&mut self, values: &[(&str, Option<&str>)]) {
        let (automations, generation) = self.settings.automations_with_gen();
        if self.generation != Some(generation) {
            // The user edited the list: memories of the old one mean nothing.
            self.engine = Engine::new(automations.len());
            self.generation = Some(generation);
        }
        let local = crate::clock::local().map(|l| LocalTime {
            day: l.days,
            minute: l.minute_of_day(),
        });
        for index in self.engine.tick(
            &automations,
            Now {
                ms: now_ms(),
                local,
            },
            values,
        ) {
            self.act(&automations[index], values);
        }
    }

    fn act(&mut self, automation: &Automation, values: &[(&str, Option<&str>)]) {
        match automation.action {
            Action::Send => {
                let mut text = String::new();
                let _ = render_with(&automation.text, values, &*self.settings, &mut text);
                self.outbox.push(text);
            }
            Action::UpdateStatus => self.live.want_update(),
        }
    }

    /// The bot, when there is one, Wi-Fi is up and no retry is waited for.
    fn ready(&mut self) -> Option<Bot> {
        let Some(bot) = self.settings.bot() else {
            self.status
                .set_telegram("бот не налаштовано, повідомлення чекають");
            return None;
        };
        if !matches!(self.status.link(), Link::Connected { .. }) {
            self.status.set_telegram("чекає на Wi-Fi");
            self.waiting = true;
            return None;
        }
        if std::mem::take(&mut self.waiting) {
            // Otherwise "waiting for Wi-Fi" stays until the next message goes out.
            self.status.set_telegram("на зв'язку");
        }
        (now_ms() >= self.retry_at_ms).then_some(bot)
    }

    fn send_queued(&mut self, bot: &Bot, message: &str) -> Result<(), String> {
        telegram::send(bot, message)?;
        self.outbox.delivered();
        self.status.set_pending(self.outbox.len());
        self.status.set_telegram("останнє повідомлення доставлено");
        Ok(())
    }

    fn update_status(&mut self, bot: &Bot, values: &[(&str, Option<&str>)]) -> Result<(), String> {
        let config = self.settings.status_config();
        let step = self.live.decide(&config, now_ms(), values);
        if step == Step::Wait {
            return Ok(());
        }
        // Read only now: most ticks wait, and NVS is not read every second.
        let template = self
            .settings
            .template(texts::STATUS_TEMPLATE)
            .unwrap_or_default();
        let settings = self.settings.clone();
        let render = |out: &mut dyn fmt::Write| render_with(&template, values, &*settings, out);
        match step {
            Step::Wait => Ok(()),
            Step::Edit(id) => self.edit_status(bot, id, &render),
            Step::Replace(id) => {
                telegram::delete(bot, id)?;
                self.send_status(bot, &config, values, &render)
            }
            Step::Send => self.send_status(bot, &config, values, &render),
        }
    }

    fn edit_status(&mut self, bot: &Bot, id: i64, render: &Render) -> Result<(), String> {
        match telegram::edit_with(bot, id, render)? {
            Outcome::Done => {
                self.live.edited(now_ms());
                self.status.set_telegram("повідомлення оновлено");
                Ok(())
            }
            // Deleted in the chat: the next tick sends a new one.
            Outcome::Gone => {
                self.live.gone();
                self.settings.save_live(None).map_err(|e| e.to_string())
            }
        }
    }

    fn send_status(
        &mut self,
        bot: &Bot,
        config: &StatusConfig,
        values: &[(&str, Option<&str>)],
        render: &Render,
    ) -> Result<(), String> {
        let id = telegram::send_with(bot, render)?;
        self.live.sent(id, now_ms(), config, values);
        self.seen_sent = telegram::sent_count();
        self.status.set_telegram("останнє повідомлення доставлено");
        self.settings
            .save_live(self.live.live())
            .map_err(|e| e.to_string())
    }
}

/// What Telegram waits for while the device starts.
fn starting(turn: Starting) -> &'static str {
    match turn {
        Starting::Wifi => "чекає на Wi-Fi",
        Starting::Bms => "чекає на дані BMS",
        Starting::Server | Starting::Telegram => "чекає на сервер підтримки",
    }
}
