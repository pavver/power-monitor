//! Telegram: keeps the live status message in the chat and sends the
//! automations' messages; waits for Wi-Fi and the bot, retries failed
//! sends. Only in builds with the `telegram` feature.

use std::fmt;
use std::sync::Arc;

use autotext::automation::{Action, Automation, Engine, LocalTime, Now};
use autotext::status::{Status as LiveStatus, StatusConfig, Step};
use autotext::template::render_with;
use power_core::api::Link;
use power_core::outbox::Outbox;
use power_core::power::Line;
use power_core::settings::Bot;
use power_core::startup::Step as Starting;
use power_core::telegram::Fitting;
use power_core::telegram::Outcome;
use power_core::texts::{self, Snapshot};

use crate::settings::Settings;
use crate::status::{now_ms, Status};
use crate::telegram;

const RETRY_MS: u64 = 15_000;
const OUTBOX_CAPACITY: usize = 8;

/// Writes the status message's text.
type Render<'a> = dyn Fn(&mut dyn fmt::Write) -> fmt::Result + 'a;

pub struct Messenger {
    settings: Arc<Settings>,
    status: Arc<Status>,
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
}

impl Messenger {
    pub fn new(settings: Arc<Settings>, status: Arc<Status>) -> Self {
        Self {
            live: LiveStatus::new(settings.live()),
            settings,
            status,
            engine: Engine::default(),
            generation: None,
            outbox: Outbox::new(OUTBOX_CAPACITY),
            seen_sent: telegram::sent_count(),
            retry_at_ms: 0,
            waiting: false,
        }
    }

    /// One second's work, with what was measured now.
    pub fn tick(&mut self, snap: &Snapshot) {
        // Taken once: the two passes of a streamed request render the same text.
        let values = texts::values(snap);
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
        if let Err(error) = self.send_next(&bot, &values, snap.mains.is_some()) {
            self.failed(&bot, &error);
        }
    }

    /// `line` changed: the status goes out at once if it is an important one.
    pub fn power_changed(&mut self, line: Line) {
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

    /// An update is about to be written: nothing more goes out.
    pub fn stand_down(&self) {
        self.status.set_telegram("зупинено на час оновлення");
    }

    /// A waiting message first, else the live status.
    fn send_next(
        &mut self,
        bot: &Bot,
        values: &[(&str, Option<&str>)],
        mains_known: bool,
    ) -> Result<(), String> {
        match self.outbox.next().cloned() {
            Some(message) => self.send_queued(bot, &message),
            None if mains_known => self.update_status(bot, values),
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
                // Through `Fitting`: a template giving more than Telegram
                // takes would otherwise need one block as big, and the
                // allocation failing restarts the device.
                let mut text = String::new();
                let mut fitting = Fitting::new(&mut text);
                if let Err(error) =
                    render_with(&automation.text, values, &*self.settings, &mut fitting)
                {
                    log::warn!("automation text: {error:?}");
                }
                // Telegram refuses an empty or overlong text, and a refused
                // one would hold up every message after it.
                match power_core::telegram::fit_text(&text) {
                    Some(text) => self.outbox.push(text),
                    None => log::info!("automation text: empty, nothing sent"),
                }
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

    /// Sends the first waiting message. One Telegram refuses as such is
    /// dropped: sent again it would be refused again, holding up the rest.
    fn send_queued(&mut self, bot: &Bot, message: &str) -> Result<(), String> {
        let shown = match telegram::send(bot, message) {
            Ok(_) => "останнє повідомлення доставлено".to_string(),
            Err(error) if power_core::telegram::message_refused(&error) => {
                log::warn!("telegram: dropping a message: {error}");
                format!("повідомлення не надіслано: {error}")
            }
            Err(error) => return Err(error),
        };
        self.outbox.delivered();
        self.status.set_pending(self.outbox.len());
        self.status.set_telegram(shown);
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
        // Bounded: Telegram refuses a longer text, and would be asked again
        // every tick.
        let render = |out: &mut dyn fmt::Write| {
            render_with(&template, values, &*settings, &mut Fitting::new(out))
        };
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
