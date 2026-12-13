//! The preset: settings built into one device's firmware, so that whoever
//! installs it need not set them on the page. Each holds until the owner
//! saves their own, and comes back after a factory reset. A build without
//! them is the bare firmware the owner sets up from scratch.
//!
//! They come as variables of the build (see `build`): the support server
//! keeps them per device, and the firmware's build script checks them.

use crate::auth::NewPassword;
use crate::clock::TimeZone;
use crate::form;
use crate::settings::{Battery, Bot, Mqtt, SettingsError, WifiCredentials};

/// The variables a preset is made of, in the order `env` gives them.
pub const VARIABLES: [&str; 14] = [
    "WIFI_SSID",
    "WIFI_PASSWORD",
    "BOT_TOKEN",
    "BOT_CHAT_ID",
    "BOT_THREAD_ID",
    "PAGE_PASSWORD",
    "TIME_ZONE",
    "MQTT_ENABLED",
    "MQTT_HOST",
    "MQTT_PORT",
    "MQTT_USER",
    "MQTT_PASSWORD",
    "BMS_ADDRESS",
    "BMS_NAME",
];

/// What a build brings; `None`: the owner sets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preset {
    pub wifi: Option<WifiCredentials>,
    pub bot: Option<Bot>,
    pub page_password: Option<NewPassword>,
    pub time_zone: Option<TimeZone>,
    pub mqtt: Option<Mqtt>,
    /// The JK BMS to read from the first start.
    pub bms: Option<Battery>,
}

impl Preset {
    /// Reads the variables through `var`; a blank one counts as unset. The
    /// error names the variable and what is wrong with it.
    pub fn from_vars<'a>(var: impl Fn(&str) -> Option<&'a str>) -> Result<Self, String> {
        let get = |name: &str| var(name).filter(|value| !value.trim().is_empty());
        Ok(Self {
            wifi: wifi(get("WIFI_SSID"), get("WIFI_PASSWORD"))?,
            bot: bot(get("BOT_TOKEN"), get("BOT_CHAT_ID"), get("BOT_THREAD_ID"))?,
            page_password: get("PAGE_PASSWORD")
                .map(|text| NewPassword::parse(text).map_err(|e| named("PAGE_PASSWORD", e)))
                .transpose()?,
            time_zone: get("TIME_ZONE")
                .map(|text| TimeZone::parse(text).map_err(|e| named("TIME_ZONE", e)))
                .transpose()?,
            mqtt: mqtt(&get)?,
            bms: bms(get("BMS_ADDRESS"), get("BMS_NAME"))?,
        })
    }

    /// Each set variable with its value, in `VARIABLES` order: what
    /// `from_vars` reads back into this preset.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let mut env = Vec::new();
        let mut put = |name, value: &str| {
            if !value.is_empty() {
                env.push((name, value.to_string()));
            }
        };
        if let Some(wifi) = &self.wifi {
            put("WIFI_SSID", wifi.ssid());
            put("WIFI_PASSWORD", wifi.password());
        }
        if let Some(bot) = &self.bot {
            let to = bot.destination();
            put("BOT_TOKEN", bot.token().as_str());
            put("BOT_CHAT_ID", &to.chat_id.to_string());
            put(
                "BOT_THREAD_ID",
                &to.thread_id.map(|id| id.to_string()).unwrap_or_default(),
            );
        }
        if let Some(password) = &self.page_password {
            put("PAGE_PASSWORD", password.as_str());
        }
        if let Some(tz) = &self.time_zone {
            put("TIME_ZONE", tz.as_str());
        }
        if let Some(mqtt) = &self.mqtt {
            put("MQTT_ENABLED", if mqtt.enabled { "1" } else { "0" });
            put("MQTT_HOST", mqtt.host());
            put("MQTT_PORT", &mqtt.port().to_string());
            put("MQTT_USER", mqtt.user());
            put("MQTT_PASSWORD", mqtt.password());
        }
        if let Some(bms) = &self.bms {
            put("BMS_ADDRESS", &bms.address_text());
            put("BMS_NAME", &bms.name);
        }
        env
    }
}

fn named(name: &str, error: impl std::fmt::Display) -> String {
    format!("{name}: {error}")
}

/// The variable a settings error is about.
fn variable_of(error: SettingsError) -> &'static str {
    match error {
        SettingsError::Ssid => "WIFI_SSID",
        SettingsError::WifiPassword => "WIFI_PASSWORD",
        SettingsError::BotToken => "BOT_TOKEN",
        SettingsError::ChatId => "BOT_CHAT_ID",
        SettingsError::ThreadId => "BOT_THREAD_ID",
        SettingsError::MqttHost => "MQTT_HOST",
        SettingsError::MqttPort => "MQTT_PORT",
        _ => "MQTT_USER/MQTT_PASSWORD",
    }
}

fn settings(error: SettingsError) -> String {
    named(variable_of(error), error)
}

/// A password alone is refused: it would be for no network.
fn wifi(ssid: Option<&str>, password: Option<&str>) -> Result<Option<WifiCredentials>, String> {
    match (ssid, password) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(named(
            "WIFI_SSID",
            "задайте назву мережі разом з WIFI_PASSWORD.",
        )),
        (Some(ssid), password) => WifiCredentials::parse(ssid, password.unwrap_or(""))
            .map(Some)
            .map_err(settings),
    }
}

/// The token and the chat together, the topic only with them.
fn bot(
    token: Option<&str>,
    chat: Option<&str>,
    thread: Option<&str>,
) -> Result<Option<Bot>, String> {
    match (token, chat) {
        (None, None) if thread.is_none() => Ok(None),
        (None, _) => Err(named(
            "BOT_TOKEN",
            "задайте токен бота разом з BOT_CHAT_ID.",
        )),
        (Some(_), None) => Err(named("BOT_CHAT_ID", "задайте чат разом з BOT_TOKEN.")),
        (Some(token), Some(chat)) => {
            let fields = [
                ("token", token),
                ("chat_id", chat),
                ("thread_id", thread.unwrap_or("")),
            ];
            Bot::from_form(&form::encode(&fields))
                .map(Some)
                .map_err(settings)
        }
    }
}

/// The address, and the name the page shows with it.
fn bms(address: Option<&str>, name: Option<&str>) -> Result<Option<Battery>, String> {
    match (address, name) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(named("BMS_ADDRESS", "задайте адресу BMS разом з BMS_NAME.")),
        (Some(address), name) => {
            let fields = [("address", address.trim()), ("name", name.unwrap_or(""))];
            Battery::from_form(&form::encode(&fields))
                .map(Some)
                .map_err(|error| named("BMS_ADDRESS", error))
        }
    }
}

/// Any MQTT variable brings the broker; what is not given is the default.
fn mqtt<'a>(get: &impl Fn(&str) -> Option<&'a str>) -> Result<Option<Mqtt>, String> {
    if [
        "MQTT_ENABLED",
        "MQTT_HOST",
        "MQTT_PORT",
        "MQTT_USER",
        "MQTT_PASSWORD",
    ]
    .iter()
    .all(|name| get(name).is_none())
    {
        return Ok(None);
    }
    let enabled = match get("MQTT_ENABLED").map(str::trim) {
        None | Some("0") => "",
        Some("1") => "1",
        Some(_) => return Err(named("MQTT_ENABLED", "1 (увімкнено) або 0.")),
    };
    let default = Mqtt::default();
    let fields = [
        ("enabled", enabled),
        ("host", get("MQTT_HOST").unwrap_or("")),
        ("port", get("MQTT_PORT").unwrap_or("")),
        ("user", get("MQTT_USER").unwrap_or(default.user())),
        (
            "password",
            get("MQTT_PASSWORD").unwrap_or(default.password()),
        ),
    ];
    Mqtt::from_form(&form::encode(&fields))
        .map(Some)
        .map_err(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn read(pairs: &[(&str, &str)]) -> Result<Preset, String> {
        let vars: HashMap<&str, &str> = pairs.iter().copied().collect();
        Preset::from_vars(|name| vars.get(name).copied())
    }

    const TOKEN: &str = "123456789:AAHabcdefghijklmnopqrstuvwxyz0123";

    #[test]
    fn no_variables_is_the_bare_firmware() {
        assert_eq!(read(&[]), Ok(Preset::default()));
        assert_eq!(
            read(&[("WIFI_SSID", ""), ("BOT_TOKEN", " ")]),
            Ok(Preset::default())
        );
        assert!(Preset::default().env().is_empty());
    }

    #[test]
    fn every_part_reads_back_from_its_variables() {
        let pairs = [
            ("WIFI_SSID", "home net"),
            ("WIFI_PASSWORD", "12312312"),
            ("BOT_TOKEN", TOKEN),
            ("BOT_CHAT_ID", "-1001234567890"),
            ("BOT_THREAD_ID", "7"),
            ("PAGE_PASSWORD", "open sesame"),
            ("TIME_ZONE", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
            ("MQTT_ENABLED", "1"),
            ("MQTT_HOST", "10.0.0.5"),
            ("MQTT_PORT", "1884"),
            ("MQTT_USER", "ha"),
            ("MQTT_PASSWORD", "secret"),
            ("BMS_ADDRESS", "C8:47:80:71:2A:92"),
            ("BMS_NAME", "60318482F000114"),
        ];
        let preset = read(&pairs).unwrap();
        let bms = preset.bms.as_ref().unwrap();
        assert_eq!(
            (bms.address_text(), bms.name.as_str(), bms.random),
            ("C8:47:80:71:2A:92".to_string(), "60318482F000114", false)
        );
        assert_eq!(
            preset.wifi.as_ref().map(|w| (w.ssid(), w.password())),
            Some(("home net", "12312312"))
        );
        let bot = preset.bot.as_ref().unwrap();
        assert_eq!(
            (
                bot.token().as_str(),
                bot.destination().chat_id,
                bot.destination().thread_id
            ),
            (TOKEN, -1_001_234_567_890, Some(7))
        );
        assert_eq!(
            preset.page_password.as_ref().map(NewPassword::as_str),
            Some("open sesame")
        );
        let mqtt = preset.mqtt.as_ref().unwrap();
        assert_eq!(
            (
                mqtt.enabled,
                mqtt.host(),
                mqtt.port(),
                mqtt.user(),
                mqtt.password()
            ),
            (true, "10.0.0.5", 1884, "ha", "secret")
        );
        let env: Vec<(&str, String)> = pairs
            .iter()
            .map(|(name, value)| (*name, value.to_string()))
            .collect();
        assert_eq!(preset.env(), env);
    }

    #[test]
    fn a_bms_needs_only_its_address() {
        let preset = read(&[("BMS_ADDRESS", "c8:47:80:71:2a:92")]).unwrap();
        let bms = preset.bms.as_ref().unwrap();
        assert_eq!(
            (bms.address_text(), bms.name.as_str()),
            ("C8:47:80:71:2A:92".to_string(), "")
        );
        assert_eq!(
            preset.env(),
            [("BMS_ADDRESS", "C8:47:80:71:2A:92".to_string())]
        );
    }

    #[test]
    fn an_open_network_needs_only_its_name() {
        let preset = read(&[("WIFI_SSID", "cafe")]).unwrap();
        assert_eq!(
            preset.wifi.as_ref().map(WifiCredentials::password),
            Some("")
        );
        assert_eq!(preset.env(), [("WIFI_SSID", "cafe".to_string())]);
    }

    #[test]
    fn mqtt_takes_the_defaults_for_what_is_not_given() {
        let preset = read(&[("MQTT_ENABLED", "1")]).unwrap();
        let mut expected = Mqtt::default();
        expected.enabled = true;
        assert_eq!(preset.mqtt, Some(expected));
        // Off, but aimed at another broker: the owner only switches it on.
        let mqtt = read(&[("MQTT_HOST", "broker.lan")]).unwrap().mqtt.unwrap();
        assert_eq!(
            (mqtt.enabled, mqtt.host(), mqtt.user()),
            (false, "broker.lan", Mqtt::default().user())
        );
    }

    #[test]
    fn a_part_given_by_halves_is_refused_by_name() {
        let refused = |pairs: &[(&str, &str)], name: &str| {
            let error = read(pairs).unwrap_err();
            assert!(error.starts_with(name), "{error:?} should name {name}");
        };
        refused(&[("WIFI_PASSWORD", "12312312")], "WIFI_SSID");
        refused(
            &[("WIFI_SSID", "home"), ("WIFI_PASSWORD", "short")],
            "WIFI_PASSWORD",
        );
        refused(&[("BOT_TOKEN", TOKEN)], "BOT_CHAT_ID");
        refused(&[("BOT_CHAT_ID", "5")], "BOT_TOKEN");
        refused(&[("BOT_THREAD_ID", "5")], "BOT_TOKEN");
        refused(&[("BOT_TOKEN", "nope"), ("BOT_CHAT_ID", "5")], "BOT_TOKEN");
        refused(&[("BOT_TOKEN", TOKEN), ("BOT_CHAT_ID", "x")], "BOT_CHAT_ID");
        refused(
            &[
                ("BOT_TOKEN", TOKEN),
                ("BOT_CHAT_ID", "5"),
                ("BOT_THREAD_ID", "-1"),
            ],
            "BOT_THREAD_ID",
        );
        refused(&[("PAGE_PASSWORD", "abc")], "PAGE_PASSWORD");
        refused(&[("TIME_ZONE", "not a zone")], "TIME_ZONE");
        refused(&[("MQTT_ENABLED", "yes")], "MQTT_ENABLED");
        refused(&[("MQTT_PORT", "0")], "MQTT_PORT");
        refused(&[("WIFI_SSID", &"x".repeat(33))], "WIFI_SSID");
        refused(&[("MQTT_HOST", "a b")], "MQTT_HOST");
        refused(&[("MQTT_USER", &"u".repeat(65))], "MQTT_USER");
        refused(&[("BMS_ADDRESS", "C8:47:80")], "BMS_ADDRESS");
        refused(&[("BMS_NAME", "JK")], "BMS_ADDRESS");
    }
}
