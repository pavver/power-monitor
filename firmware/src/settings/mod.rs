//! Saved settings: NVS plus an in-memory copy. Each part has one writer —
//! Wi-Fi and last address: the network thread; bot, messages and the page
//! password, BMS, divider, second mains input, MQTT, remote support: the web server; the remote
//! identity: the remote thread, once.

#[cfg(bms)]
mod bms;
mod built_in;
#[cfg(feature = "bms-felicity")]
mod felicity;
#[cfg(all(inverter, not(feature = "inverter-probe")))]
mod inverter;
#[cfg(feature = "remote")]
mod remote;
#[cfg(feature = "texts")]
mod texts;
#[cfg(any(feature = "bms-wired-auto", feature = "inverter-auto"))]
mod wire;

#[cfg(feature = "texts")]
use std::sync::atomic::AtomicU32;
use std::sync::{Mutex, PoisonError, RwLock};

#[cfg(feature = "texts")]
use autotext::automation::Automation;
#[cfg(feature = "texts")]
use autotext::status::StatusConfig;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use power_core::api::{self, Stage};
use power_core::auth::PasswordHash;
use power_core::clock::TimeZone;
use power_core::pack::Pack;
use power_core::power::{Line, PowerState};
#[cfg(feature = "remote")]
use power_core::remote::RemoteSettings;
#[cfg(feature = "mqtt")]
use power_core::settings::Mqtt;
use power_core::settings::{mains2, Bot, Divider, Messages, SettingsError, WifiCredentials};
#[cfg(feature = "texts")]
use power_core::texts::Templates;

use built_in::{
    built_in_divider, built_in_pack, built_in_password, built_in_preset, BUILT_IN_MAINS2,
};

const NAMESPACE: &str = "monitor";
/// One key per `Messages::fields`, each text in its own value: NVS caps one
/// string at 4000 bytes, which all texts in one form could pass.
const TEXTS_NAMESPACE: &str = "texts";
const WIFI: &str = "wifi";
const BOT: &str = "bot";
const PASSWORD: &str = "password";
const LAST_IP: &str = "last_ip";
const QUICK_BOOTS: &str = "quick_boots";
const RESUME_POWER: &str = "resume_power";
const RESUME_POWER2: &str = "resume_power2";
/// Where firmware before `MAINS2=1` kept the second input switched on.
const RETIRED_MAINS2: &str = "mains2";
/// Whether input 2 is watched, when the owner chose it on the page.
const INPUT2: &str = "input2";
#[cfg(feature = "mqtt")]
const MQTT: &str = "mqtt";
const DIVIDER: &str = "divider";
const PACK: &str = "pack";
const TZ: &str = "tz";

pub struct Settings {
    pub(super) nvs: Mutex<EspNvs<NvsDefault>>,
    pub(super) texts: Mutex<EspNvs<NvsDefault>>,
    pub(super) tpl: Mutex<EspNvs<NvsDefault>>,
    pub(super) auto: Mutex<EspNvs<NvsDefault>>,
    wifi: RwLock<Option<WifiCredentials>>,
    bot: RwLock<Option<Bot>>,
    messages: RwLock<Messages>,
    password: RwLock<Option<PasswordHash>>,
    last_ip: RwLock<Option<String>>,
    #[cfg(bms)]
    battery: RwLock<Option<power_core::settings::Battery>>,
    #[cfg(feature = "bms-felicity")]
    felicity: RwLock<Option<power_core::felicity::Saved>>,
    divider: RwLock<Option<Divider>>,
    pack: RwLock<Option<Pack>>,
    /// Input 2 is watched in this run; a change on the page takes effect at the restart it brings.
    mains2: bool,
    #[cfg(feature = "mqtt")]
    mqtt: RwLock<Mqtt>,
    time_zone: RwLock<TimeZone>,
    #[cfg(feature = "remote")]
    remote: RwLock<RemoteSettings>,
    #[cfg(feature = "texts")]
    pub(super) templates: RwLock<Templates>,
    #[cfg(feature = "texts")]
    pub(super) automations: RwLock<Vec<Automation>>,
    #[cfg(feature = "texts")]
    pub(super) auto_generation: AtomicU32,
    #[cfg(feature = "texts")]
    pub(super) status_config: RwLock<StatusConfig>,
}

impl Settings {
    /// Loads what is stored; a part that is missing or no longer valid counts as unset.
    pub fn load(partition: EspDefaultNvsPartition) -> anyhow::Result<Self> {
        let nvs = EspNvs::new(partition.clone(), NAMESPACE, true)?;
        let texts = EspNvs::new(partition.clone(), TEXTS_NAMESPACE, true)?;
        let tpl = EspNvs::new(partition.clone(), "tpl", true)?;
        let auto = EspNvs::new(partition, "auto", true)?;
        #[cfg(feature = "texts")]
        let (templates, automations, status_config) = Self::load_texts(&tpl, &auto, &nvs)?;
        let preset = built_in_preset();
        let wifi = read(&nvs, WIFI, WifiCredentials::from_form).or(preset.wifi);
        let bot = read(&nvs, BOT, Bot::from_form).or(preset.bot);
        let messages =
            Messages::from_stored(|key| read(&texts, key, |s| Ok::<_, ()>(s.to_string())));
        let kept = read(&nvs, PASSWORD, |s| Ok::<_, ()>(s.to_string()));
        let password = PasswordHash::from_kept(kept.as_deref(), built_in_password());
        let last_ip = read(&nvs, LAST_IP, |s| Ok::<_, ()>(s.to_string()));
        #[cfg(bms)]
        let battery = bms::load(&nvs, preset.bms.clone());
        #[cfg(feature = "bms-felicity")]
        let felicity = felicity::load(&nvs);
        let stored = read(&nvs, DIVIDER, |s| Ok::<_, ()>(s.to_string()));
        let divider = Divider::from_stored(stored.as_deref(), built_in_divider());
        let pack = Pack::from_stored(
            read(&nvs, PACK, |s| Ok::<_, ()>(s.to_string())).as_deref(),
            built_in_pack(),
        );
        if let Err(error) = nvs.remove(RETIRED_MAINS2) {
            log::warn!("settings: removing the retired mains2 key: {error}");
        }
        let stored = read(&nvs, INPUT2, |s| Ok::<_, ()>(s.to_string()));
        let mains2 = mains2::from_stored(stored.as_deref(), BUILT_IN_MAINS2);
        #[cfg(feature = "mqtt")]
        let mqtt = read(&nvs, MQTT, Mqtt::from_form)
            .or(preset.mqtt)
            .unwrap_or_default();
        let time_zone = read(&nvs, TZ, TimeZone::parse)
            .or(preset.time_zone)
            .unwrap_or_default();
        #[cfg(feature = "remote")]
        let remote = remote::load(&nvs);
        Ok(Self {
            nvs: Mutex::new(nvs),
            texts: Mutex::new(texts),
            tpl: Mutex::new(tpl),
            auto: Mutex::new(auto),
            wifi: RwLock::new(wifi),
            bot: RwLock::new(bot),
            messages: RwLock::new(messages),
            password: RwLock::new(password),
            last_ip: RwLock::new(last_ip),
            #[cfg(bms)]
            battery: RwLock::new(battery),
            #[cfg(feature = "bms-felicity")]
            felicity: RwLock::new(felicity),
            divider: RwLock::new(divider),
            pack: RwLock::new(pack),
            mains2,
            #[cfg(feature = "mqtt")]
            mqtt: RwLock::new(mqtt),
            time_zone: RwLock::new(time_zone),
            #[cfg(feature = "remote")]
            remote: RwLock::new(remote),
            #[cfg(feature = "texts")]
            templates: RwLock::new(templates),
            #[cfg(feature = "texts")]
            automations: RwLock::new(automations),
            #[cfg(feature = "texts")]
            auto_generation: AtomicU32::new(0),
            #[cfg(feature = "texts")]
            status_config: RwLock::new(status_config),
        })
    }

    pub fn wifi(&self) -> Option<WifiCredentials> {
        self.wifi
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn bot(&self) -> Option<Bot> {
        self.bot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How far the setup has got.
    pub fn stage(&self) -> Stage {
        // A build without Telegram has no bot to set up.
        let bot_done = !cfg!(feature = "telegram") || self.bot().is_some();
        api::stage(self.wifi().is_some(), bot_done)
    }

    /// Runs `use_them` on the texts as they are, without copying them all.
    pub fn with_messages<T>(&self, use_them: impl FnOnce(&Messages) -> T) -> T {
        use_them(&self.messages.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn save_wifi(&self, wifi: WifiCredentials) -> anyhow::Result<()> {
        self.keep(WIFI, Some(wifi.to_form()), &self.wifi, Some(wifi))
    }

    #[cfg(feature = "telegram")]
    pub fn save_bot(&self, bot: Bot) -> anyhow::Result<()> {
        self.keep(BOT, Some(bot.to_form()), &self.bot, Some(bot))
    }

    /// Drops the owner's own bot: the build's, if any, takes over.
    #[cfg(feature = "telegram")]
    pub fn forget_bot(&self) -> anyhow::Result<()> {
        self.keep(BOT, None, &self.bot, built_in_preset().bot)
    }

    /// The build's bot's chat while an own bot is stored over it.
    pub fn bot_built_in(&self) -> Option<i64> {
        let own = read(
            &self.nvs.lock().unwrap_or_else(PoisonError::into_inner),
            BOT,
            Bot::from_form,
        )
        .is_some();
        let built_in = own.then(built_in_preset).and_then(|preset| preset.bot);
        built_in.map(|bot| bot.destination().chat_id)
    }

    /// Changes one field of the texts (see Messages::set) and stores only it.
    pub fn save_message_field(
        &self,
        query: &str,
        value: &str,
    ) -> anyhow::Result<Result<(), SettingsError>> {
        let mut messages = self
            .messages
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut updated = messages.clone();
        let (key, value) = match updated.set(query, value) {
            Ok(stored) => stored,
            Err(e) => return Ok(Err(e)),
        };
        self.texts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_str(key, &value)?;
        *messages = updated;
        Ok(Ok(()))
    }

    pub fn password(&self) -> Option<PasswordHash> {
        self.password
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `None` opens the page to everyone again, a built-in password too.
    pub fn save_password(&self, password: Option<PasswordHash>) -> anyhow::Result<()> {
        self.keep(
            PASSWORD,
            Some(PasswordHash::to_kept(password.as_ref())),
            &self.password,
            password,
        )
    }

    pub fn last_ip(&self) -> Option<String> {
        self.last_ip
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn save_last_ip(&self, ip: &str) -> anyhow::Result<()> {
        self.write(LAST_IP, ip)?;
        *self.last_ip.write().unwrap_or_else(PoisonError::into_inner) = Some(ip.to_string());
        Ok(())
    }

    pub fn divider(&self) -> Option<Divider> {
        *self.divider.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None`: no divider fitted, the battery voltage is not read.
    pub fn save_divider(&self, divider: Option<Divider>) -> anyhow::Result<()> {
        self.keep(
            DIVIDER,
            Some(Divider::to_stored(divider)),
            &self.divider,
            divider,
        )
    }

    /// The pack the charge is estimated for without a BMS.
    pub fn pack(&self) -> Option<Pack> {
        *self.pack.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None`: the charge is not estimated; kept too, so the build's pack
    /// does not come back after a restart.
    pub fn save_pack(&self, pack: Option<Pack>) -> anyhow::Result<()> {
        self.keep(PACK, Some(Pack::to_stored(pack)), &self.pack, pack)
    }

    /// Whether input 2 is watched in this run.
    pub fn mains2(&self) -> bool {
        self.mains2
    }

    /// Keeps the owner's choice for input 2; it is watched (or not) from the next start.
    pub fn save_mains2(&self, on: bool) -> anyhow::Result<()> {
        self.write(INPUT2, mains2::to_stored(on))
    }

    /// The MQTT broker for Home Assistant, switched off until saved.
    #[cfg(feature = "mqtt")]
    pub fn mqtt(&self) -> Mqtt {
        self.mqtt
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[cfg(feature = "mqtt")]
    pub fn save_mqtt(&self, mqtt: Mqtt) -> anyhow::Result<()> {
        self.keep(MQTT, Some(mqtt.to_form()), &self.mqtt, mqtt)
    }

    pub fn time_zone(&self) -> TimeZone {
        self.time_zone
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn save_time_zone(&self, tz: TimeZone) -> anyhow::Result<()> {
        self.write(TZ, tz.as_str())?;
        crate::clock::apply(&tz);
        *self
            .time_zone
            .write()
            .unwrap_or_else(PoisonError::into_inner) = tz;
        Ok(())
    }

    /// Quick start-ups in a row before this one (see power_core::reset).
    pub fn quick_boots(&self) -> u32 {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_u32(QUICK_BOOTS)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    pub fn set_quick_boots(&self, count: u32) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_u32(QUICK_BOOTS, count)?;
        Ok(())
    }

    /// The state of `line` seen just before a planned restart, for the next start.
    pub fn keep_power_for_restart(&self, line: Line, state: PowerState) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_u8(resume_key(line), state.to_stored())?;
        Ok(())
    }

    /// The state of `line` kept by a planned restart, if any; it is used up.
    pub fn take_kept_power(&self, line: Line) -> anyhow::Result<Option<PowerState>> {
        let nvs = self.nvs.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = nvs.get_u8(resume_key(line))?;
        if kept.is_some() {
            nvs.remove(resume_key(line))?;
        }
        Ok(kept.and_then(PowerState::from_stored))
    }

    /// Wipes everything this device stored; takes effect after a restart.
    pub fn factory_reset(&self) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .erase_all()?;
        self.texts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .erase_all()?;
        self.tpl
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .erase_all()?;
        self.auto
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .erase_all()?;
        Ok(())
    }

    pub(super) fn write(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_str(key, value)?;
        Ok(())
    }

    /// Stores `stored` under `key` (`None` removes the key), then holds
    /// `value` in memory: what is held has always been stored first.
    fn keep<T>(
        &self,
        key: &str,
        stored: Option<String>,
        slot: &RwLock<T>,
        value: T,
    ) -> anyhow::Result<()> {
        match stored {
            Some(stored) => self.write(key, &stored)?,
            None => {
                self.nvs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(key)?;
            }
        }
        *slot.write().unwrap_or_else(PoisonError::into_inner) = value;
        Ok(())
    }
}

pub(super) fn read<T, E>(
    nvs: &EspNvs<NvsDefault>,
    key: &str,
    parse: fn(&str) -> Result<T, E>,
) -> Option<T> {
    // Exactly as big as the value, with its terminating zero.
    let mut buf = vec![0u8; nvs.str_len(key).ok().flatten()?];
    let stored = nvs.get_str(key, &mut buf).ok().flatten()?;
    parse(stored).ok()
}

fn resume_key(line: Line) -> &'static str {
    match line {
        Line::Mains => RESUME_POWER,
        Line::Mains2 => RESUME_POWER2,
    }
}
