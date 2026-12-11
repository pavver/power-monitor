//! Saved settings: NVS plus an in-memory copy. Each part has one writer —
//! Wi-Fi and last address: the network thread; bot, messages and the page
//! password, BMS, divider, second mains input, MQTT, remote support: the web server; the remote
//! identity: the remote thread, once.

mod texts;

use std::sync::atomic::AtomicU32;
use std::sync::{Mutex, RwLock};

use autotext::automation::Automation;
use autotext::status::StatusConfig;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use power_core::api::{self, Stage};
use power_core::auth::PasswordHash;
use power_core::clock::TimeZone;
use power_core::pack::Pack;
use power_core::power::{Line, PowerState};
use power_core::preset::Preset;
use power_core::remote::{Identity, RemoteSettings};
use power_core::settings::{
    mains2, Battery, Bot, Divider, Messages, Mqtt, SettingsError, WifiCredentials,
};
use power_core::texts::Templates;

const NAMESPACE: &str = "monitor";
/// One key per `Messages::fields`, each text in its own value: NVS caps one
/// string at 4000 bytes, which all texts in one form could pass.
const TEXTS_NAMESPACE: &str = "texts";
const WIFI: &str = "wifi";
const BOT: &str = "bot";
const PASSWORD: &str = "password";
const LAST_IP: &str = "last_ip";
const QUICK_BOOTS: &str = "quick_boots";
const BLUETOOTH_ONCE: &str = "bt_once";
const RESUME_POWER: &str = "resume_power";
const RESUME_POWER2: &str = "resume_power2";
/// Where firmware before `MAINS2=1` kept the second input switched on.
const RETIRED_MAINS2: &str = "mains2";
/// Whether input 2 is watched, when the owner chose it on the page.
const INPUT2: &str = "input2";
const MQTT: &str = "mqtt";
const BATTERY: &str = "bms";
const DIVIDER: &str = "divider";
const PACK: &str = "pack";
const TZ: &str = "tz";
const REMOTE: &str = "remote";
const IDENTITY: &str = "remote_id";
/// `REMOTE_SERVER=https://… cargo build` makes new devices call that
/// server for remote support; without it support starts switched off.
const BUILT_IN_SERVER: Option<&str> = option_env!("REMOTE_SERVER");
/// `DIVIDER_TOP_OHM=… DIVIDER_BOTTOM_OHM=… cargo build` gives new devices
/// that divider instead of the one on sheet 1; build.rs has checked the values.
const BUILT_IN_DIVIDER: [Option<&str>; 2] = [
    option_env!("DIVIDER_TOP_OHM"),
    option_env!("DIVIDER_BOTTOM_OHM"),
];
/// `PACK_CHEMISTRY=… PACK_CELLS=… cargo build`: the pack the charge is
/// estimated for without a BMS, until the owner chooses; build.rs has
/// checked the values.
const BUILT_IN_PACK: [Option<&str>; 2] = [option_env!("PACK_CHEMISTRY"), option_env!("PACK_CELLS")];
/// `DEVICE_ID=… DEVICE_SECRET=… cargo build`: the identity the support
/// server gave this device; build.rs has checked the values.
const BUILT_IN_IDENTITY: [Option<&str>; 2] =
    [option_env!("DEVICE_ID"), option_env!("DEVICE_SECRET")];
/// `MAINS2=1 cargo build`: input 2 is wired on this board, watched until
/// the owner says otherwise.
const BUILT_IN_MAINS2: bool = cfg!(mains2);

fn built_in_identity() -> Option<Identity> {
    let [id, secret] = BUILT_IN_IDENTITY;
    power_core::build::built_in_identity(id, secret)
        .ok()
        .flatten()
}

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
    battery: RwLock<Option<Battery>>,
    divider: RwLock<Option<Divider>>,
    pack: RwLock<Option<Pack>>,
    /// Input 2 is watched in this run; a change on the page takes effect at the restart it brings.
    mains2: bool,
    mqtt: RwLock<Mqtt>,
    time_zone: RwLock<TimeZone>,
    remote: RwLock<RemoteSettings>,
    pub(super) templates: RwLock<Templates>,
    pub(super) automations: RwLock<Vec<Automation>>,
    pub(super) auto_generation: AtomicU32,
    pub(super) status_config: RwLock<StatusConfig>,
}

impl Settings {
    /// Loads what is stored; a part that is missing or no longer valid counts as unset.
    pub fn load(partition: EspDefaultNvsPartition) -> anyhow::Result<Self> {
        let nvs = EspNvs::new(partition.clone(), NAMESPACE, true)?;
        let texts = EspNvs::new(partition.clone(), TEXTS_NAMESPACE, true)?;
        let tpl = EspNvs::new(partition.clone(), "tpl", true)?;
        let auto = EspNvs::new(partition, "auto", true)?;
        let (templates, automations, status_config) = Self::load_texts(&tpl, &auto, &nvs)?;
        let preset = built_in_preset();
        let wifi = read(&nvs, WIFI, WifiCredentials::from_form).or(preset.wifi);
        let bot = read(&nvs, BOT, Bot::from_form).or(preset.bot);
        let messages =
            Messages::from_stored(|key| read(&texts, key, |s| Ok::<_, ()>(s.to_string())));
        let kept = read(&nvs, PASSWORD, |s| Ok::<_, ()>(s.to_string()));
        let password = PasswordHash::from_kept(kept.as_deref(), built_in_password());
        let last_ip = read(&nvs, LAST_IP, |s| Ok::<_, ()>(s.to_string()));
        let battery = read(&nvs, BATTERY, Battery::from_form);
        let stored = read(&nvs, DIVIDER, |s| Ok::<_, ()>(s.to_string()));
        let divider = Divider::from_stored(stored.as_deref(), built_in_divider());
        let pack = Pack::from_stored(
            read(&nvs, PACK, |s| Ok::<_, ()>(s.to_string())).as_deref(),
            built_in_pack(),
        );
        let _ = nvs.remove(RETIRED_MAINS2);
        let stored = read(&nvs, INPUT2, |s| Ok::<_, ()>(s.to_string()));
        let mains2 = mains2::from_stored(stored.as_deref(), BUILT_IN_MAINS2);
        let mqtt = read(&nvs, MQTT, Mqtt::from_form)
            .or(preset.mqtt)
            .unwrap_or_default();
        let time_zone = read(&nvs, TZ, TimeZone::parse)
            .or(preset.time_zone)
            .unwrap_or_default();
        let remote = read(&nvs, REMOTE, RemoteSettings::from_form).unwrap_or_else(built_in_remote);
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
            battery: RwLock::new(battery),
            divider: RwLock::new(divider),
            pack: RwLock::new(pack),
            mains2,
            mqtt: RwLock::new(mqtt),
            time_zone: RwLock::new(time_zone),
            remote: RwLock::new(remote),
            templates: RwLock::new(templates),
            automations: RwLock::new(automations),
            auto_generation: AtomicU32::new(0),
            status_config: RwLock::new(status_config),
        })
    }

    pub fn wifi(&self) -> Option<WifiCredentials> {
        self.wifi.read().unwrap().clone()
    }

    pub fn bot(&self) -> Option<Bot> {
        self.bot.read().unwrap().clone()
    }

    /// How far the setup has got.
    pub fn stage(&self) -> Stage {
        api::stage(self.wifi().is_some(), self.bot().is_some())
    }

    /// Runs `use_them` on the texts as they are, without copying them all.
    pub fn with_messages<T>(&self, use_them: impl FnOnce(&Messages) -> T) -> T {
        use_them(&self.messages.read().unwrap())
    }

    pub fn save_wifi(&self, wifi: WifiCredentials) -> anyhow::Result<()> {
        self.keep(WIFI, Some(wifi.to_form()), &self.wifi, Some(wifi))
    }

    pub fn save_bot(&self, bot: Bot) -> anyhow::Result<()> {
        self.keep(BOT, Some(bot.to_form()), &self.bot, Some(bot))
    }

    /// Drops the owner's own bot: the build's, if any, takes over.
    pub fn forget_bot(&self) -> anyhow::Result<()> {
        self.keep(BOT, None, &self.bot, built_in_preset().bot)
    }

    /// The build's bot's chat while an own bot is stored over it.
    pub fn bot_built_in(&self) -> Option<i64> {
        let own = read(&self.nvs.lock().unwrap(), BOT, Bot::from_form).is_some();
        let built_in = own.then(built_in_preset).and_then(|preset| preset.bot);
        built_in.map(|bot| bot.destination().chat_id)
    }

    /// Changes one field of the texts (see Messages::set) and stores only it.
    pub fn save_message_field(
        &self,
        query: &str,
        value: &str,
    ) -> anyhow::Result<Result<(), SettingsError>> {
        let mut messages = self.messages.write().unwrap();
        let mut updated = messages.clone();
        let (key, value) = match updated.set(query, value) {
            Ok(stored) => stored,
            Err(e) => return Ok(Err(e)),
        };
        self.texts.lock().unwrap().set_str(key, &value)?;
        *messages = updated;
        Ok(Ok(()))
    }

    pub fn password(&self) -> Option<PasswordHash> {
        self.password.read().unwrap().clone()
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
        self.last_ip.read().unwrap().clone()
    }

    pub fn save_last_ip(&self, ip: &str) -> anyhow::Result<()> {
        self.write(LAST_IP, ip)?;
        *self.last_ip.write().unwrap() = Some(ip.to_string());
        Ok(())
    }

    pub fn battery(&self) -> Option<Battery> {
        self.battery.read().unwrap().clone()
    }

    /// `None` stops reading any BMS.
    pub fn save_battery(&self, battery: Option<Battery>) -> anyhow::Result<()> {
        self.keep(
            BATTERY,
            battery.as_ref().map(Battery::to_form),
            &self.battery,
            battery,
        )
    }

    pub fn divider(&self) -> Option<Divider> {
        *self.divider.read().unwrap()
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
        *self.pack.read().unwrap()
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
    pub fn mqtt(&self) -> Mqtt {
        self.mqtt.read().unwrap().clone()
    }

    pub fn save_mqtt(&self, mqtt: Mqtt) -> anyhow::Result<()> {
        self.keep(MQTT, Some(mqtt.to_form()), &self.mqtt, mqtt)
    }

    pub fn remote(&self) -> RemoteSettings {
        self.remote.read().unwrap().clone()
    }

    pub fn time_zone(&self) -> TimeZone {
        self.time_zone.read().unwrap().clone()
    }

    pub fn save_time_zone(&self, tz: TimeZone) -> anyhow::Result<()> {
        self.write(TZ, tz.as_str())?;
        crate::clock::apply(&tz);
        *self.time_zone.write().unwrap() = tz;
        Ok(())
    }

    pub fn save_remote(&self, remote: RemoteSettings) -> anyhow::Result<()> {
        self.keep(REMOTE, Some(remote.to_form()), &self.remote, remote)
    }

    /// Who this device is to the remote server: the one built in for it
    /// (see `power_core::build`), else an id from the board's MAC with a
    /// secret made once and kept (see `Identity::bound`).
    pub fn identity(&self) -> anyhow::Result<Identity> {
        if let Some(identity) = built_in_identity() {
            return Ok(identity);
        }
        let stored = read(&self.nvs.lock().unwrap(), IDENTITY, |s| {
            Identity::from_form(s).ok_or(())
        });
        let (identity, changed) = Identity::bound(crate::mac(), stored, &crate::random());
        if changed {
            self.write(IDENTITY, &identity.to_form())?;
        }
        Ok(identity)
    }

    /// Quick start-ups in a row before this one (see power_core::reset).
    pub fn quick_boots(&self) -> u32 {
        self.nvs
            .lock()
            .unwrap()
            .get_u32(QUICK_BOOTS)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    pub fn set_quick_boots(&self, count: u32) -> anyhow::Result<()> {
        self.nvs.lock().unwrap().set_u32(QUICK_BOOTS, count)?;
        Ok(())
    }

    /// Keep Bluetooth at the next start even with no BMS saved, to look for one.
    pub fn ask_bluetooth_once(&self) -> anyhow::Result<()> {
        self.nvs.lock().unwrap().set_u8(BLUETOOTH_ONCE, 1)?;
        Ok(())
    }

    /// Whether this start was asked to keep Bluetooth; the request is used up.
    pub fn take_bluetooth_once(&self) -> anyhow::Result<bool> {
        let nvs = self.nvs.lock().unwrap();
        let asked = nvs.get_u8(BLUETOOTH_ONCE)?.is_some();
        if asked {
            nvs.remove(BLUETOOTH_ONCE)?;
        }
        Ok(asked)
    }

    /// The state of `line` seen just before a planned restart, for the next start.
    pub fn keep_power_for_restart(&self, line: Line, state: PowerState) -> anyhow::Result<()> {
        self.nvs
            .lock()
            .unwrap()
            .set_u8(resume_key(line), state.to_stored())?;
        Ok(())
    }

    /// The state of `line` kept by a planned restart, if any; it is used up.
    pub fn take_kept_power(&self, line: Line) -> anyhow::Result<Option<PowerState>> {
        let nvs = self.nvs.lock().unwrap();
        let kept = nvs.get_u8(resume_key(line))?;
        if kept.is_some() {
            nvs.remove(resume_key(line))?;
        }
        Ok(kept.and_then(PowerState::from_stored))
    }

    /// Wipes everything this device stored; takes effect after a restart.
    pub fn factory_reset(&self) -> anyhow::Result<()> {
        self.nvs.lock().unwrap().erase_all()?;
        self.texts.lock().unwrap().erase_all()?;
        self.tpl.lock().unwrap().erase_all()?;
        self.auto.lock().unwrap().erase_all()?;
        Ok(())
    }

    pub(super) fn write(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.nvs.lock().unwrap().set_str(key, value)?;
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
                self.nvs.lock().unwrap().remove(key)?;
            }
        }
        *slot.write().unwrap() = value;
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

fn built_in_remote() -> RemoteSettings {
    RemoteSettings::factory(BUILT_IN_SERVER)
}

/// The settings built in for this device (see `power_core::preset`); a
/// broken one was refused by the build, so it never comes up here.
fn built_in_preset() -> Preset {
    Preset::from_vars(built_in).unwrap_or_default()
}

/// Each preset variable with the value the build gave it. The page
/// password is built in only as its hash (see `built_in_password`).
macro_rules! built_in_vars {
    ($($name:literal),*) => { [$(($name, option_env!($name))),*] };
}
const BUILT_IN: [(&str, Option<&str>); 11] = built_in_vars!(
    "WIFI_SSID",
    "WIFI_PASSWORD",
    "BOT_TOKEN",
    "BOT_CHAT_ID",
    "BOT_THREAD_ID",
    "TIME_ZONE",
    "MQTT_ENABLED",
    "MQTT_HOST",
    "MQTT_PORT",
    "MQTT_USER",
    "MQTT_PASSWORD"
);

fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN
        .iter()
        .find(|(built, _)| *built == name)
        .and_then(|(_, value)| *value)
}

/// The page password the build brings, hashed by the build script.
fn built_in_password() -> Option<PasswordHash> {
    PasswordHash::from_stored(env!("PAGE_PASSWORD_HASH"))
}

fn built_in_pack() -> Option<Pack> {
    let [chemistry, cells] = BUILT_IN_PACK;
    Pack::built_in(chemistry, cells).ok().flatten()
}

fn built_in_divider() -> Divider {
    let [top, bottom] = BUILT_IN_DIVIDER;
    Divider::built_in(top, bottom).unwrap_or(Divider::SHEET_1)
}
