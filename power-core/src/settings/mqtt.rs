//! The MQTT broker Home Assistant listens on.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use super::SettingsError;
use crate::form;

const DEFAULT_HOST: &str = "homeassistant.local";
const DEFAULT_PORT: u16 = 1883;
/// The login the project's Home Assistant set-up gives Mosquitto: a device
/// switched on there connects without typing anything.
const DEFAULT_USER: &str = "mqttuser";
const DEFAULT_PASSWORD: &str = "passwdpasswd";
const MAX_LEN: usize = 64;

/// Where the device reports to Home Assistant. Starts switched off, aimed
/// at the Mosquitto add-on of a Home Assistant found by its usual name,
/// with the project's default login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mqtt {
    pub enabled: bool,
    host: String,
    port: u16,
    /// Empty: the broker takes anonymous clients.
    user: String,
    password: String,
}

impl Default for Mqtt {
    fn default() -> Self {
        Self {
            enabled: false,
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            user: DEFAULT_USER.into(),
            password: DEFAULT_PASSWORD.into(),
        }
    }
}

impl Mqtt {
    /// Reads `enabled` ("1" or empty), `host`, `port`, `user` and
    /// `password`; an empty host or port is the default one.
    pub fn from_form(body: &str) -> Result<Self, SettingsError> {
        let fields = form::parse(body);
        let field = |name| form::field(&fields, name);
        let (host, port) = (host(field("host"))?, port(field("port"))?);
        let (user, password) = (field("user").trim(), field("password"));
        if user.len() > MAX_LEN || password.len() > MAX_LEN {
            return Err(SettingsError::MqttLogin);
        }
        Ok(Self {
            enabled: field("enabled") == "1",
            host: host.into(),
            port,
            user: user.into(),
            password: password.into(),
        })
    }

    /// As `from_form`, but a form without a `password` field keeps the one
    /// saved: the page never sees it, so it sends one only when typed.
    pub fn from_form_keeping(body: &str, saved: &Self) -> Result<Self, SettingsError> {
        let mut mqtt = Self::from_form(body)?;
        if !form::parse(body).iter().any(|(name, _)| name == "password") {
            mqtt.password.clone_from(&saved.password);
        }
        Ok(mqtt)
    }

    pub fn to_form(&self) -> String {
        let port = self.port.to_string();
        let enabled = if self.enabled { "1" } else { "" };
        form::encode(&[
            ("enabled", enabled),
            ("host", &self.host),
            ("port", &port),
            ("user", &self.user),
            ("password", &self.password),
        ])
    }

    pub fn url(&self) -> String {
        format!("mqtt://{}:{}", self.host, self.port)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn password(&self) -> &str {
        &self.password
    }
}

fn host(typed: &str) -> Result<&str, SettingsError> {
    match typed.trim() {
        "" => Ok(DEFAULT_HOST),
        host if host.len() <= MAX_LEN && !host.contains(char::is_whitespace) => Ok(host),
        _ => Err(SettingsError::MqttHost),
    }
}

fn port(typed: &str) -> Result<u16, SettingsError> {
    match typed.trim() {
        "" => Ok(DEFAULT_PORT),
        port => port
            .parse()
            .ok()
            .filter(|&port| port != 0)
            .ok_or(SettingsError::MqttPort),
    }
}

/// As the page sees it: the password never leaves the device.
impl Serialize for Mqtt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut shown = serializer.serialize_struct("Mqtt", 5)?;
        shown.serialize_field("enabled", &self.enabled)?;
        shown.serialize_field("host", &self.host)?;
        shown.serialize_field("port", &self.port)?;
        shown.serialize_field("user", &self.user)?;
        shown.serialize_field("password_set", &!self.password.is_empty())?;
        shown.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mqtt_form(fields: &[(&str, &str)]) -> String {
        form::encode(fields)
    }

    #[test]
    fn mqtt_starts_switched_off_towards_home_assistant() {
        let mqtt = Mqtt::default();
        assert!(!mqtt.enabled);
        assert_eq!(
            (mqtt.host(), mqtt.port(), mqtt.user(), mqtt.password()),
            ("homeassistant.local", 1883, "mqttuser", "passwdpasswd")
        );
        assert_eq!(mqtt.url(), "mqtt://homeassistant.local:1883");
    }

    #[test]
    fn mqtt_keeps_what_was_typed_across_storage() {
        let typed = mqtt_form(&[
            ("enabled", "1"),
            ("host", " 192.168.88.19 "),
            ("port", "1884"),
            ("user", "monitor"),
            ("password", "p@ss word"),
        ]);
        let mqtt = Mqtt::from_form(&typed).unwrap();
        assert!(mqtt.enabled);
        assert_eq!(
            (mqtt.host(), mqtt.port(), mqtt.user(), mqtt.password()),
            ("192.168.88.19", 1884, "monitor", "p@ss word")
        );
        assert_eq!(Mqtt::from_form(&mqtt.to_form()), Ok(mqtt));
    }

    #[test]
    fn mqtt_fills_an_empty_host_or_port_with_the_defaults() {
        let mqtt =
            Mqtt::from_form(&mqtt_form(&[("enabled", "1"), ("host", ""), ("port", "")])).unwrap();
        assert_eq!((mqtt.host(), mqtt.port()), ("homeassistant.local", 1883));
    }

    #[test]
    fn mqtt_takes_a_login_up_to_its_limit() {
        let (user, password) = ("u".repeat(64), "p".repeat(64));
        let mqtt =
            Mqtt::from_form(&mqtt_form(&[("user", &user), ("password", &password)])).unwrap();
        assert_eq!((mqtt.user(), mqtt.password()), (&*user, &*password));
    }

    #[test]
    fn mqtt_rejects_a_bad_host_port_or_login() {
        for (field, value, error) in [
            ("host", "my host", SettingsError::MqttHost),
            ("host", &"h".repeat(65) as &str, SettingsError::MqttHost),
            ("port", "0", SettingsError::MqttPort),
            ("port", "65536", SettingsError::MqttPort),
            ("port", "x", SettingsError::MqttPort),
            ("user", &"u".repeat(65), SettingsError::MqttLogin),
            ("password", &"p".repeat(65), SettingsError::MqttLogin),
        ] {
            assert_eq!(
                Mqtt::from_form(&mqtt_form(&[(field, value)])),
                Err(error),
                "{field}={value}"
            );
        }
    }

    #[test]
    fn mqtt_shown_on_the_page_hides_the_password() {
        let mqtt = Mqtt::from_form(&mqtt_form(&[("user", "u"), ("password", "secret")])).unwrap();
        let shown = serde_json::to_value(&mqtt).unwrap();
        assert_eq!(
            shown,
            serde_json::json!({"enabled": false, "host": "homeassistant.local", "port": 1883, "user": "u", "password_set": true})
        );
    }

    #[test]
    fn a_form_without_a_password_keeps_the_saved_one() {
        let saved = Mqtt::from_form(&mqtt_form(&[("user", "u"), ("password", "secret")])).unwrap();
        let kept = Mqtt::from_form_keeping(&mqtt_form(&[("enabled", "1"), ("user", "u")]), &saved)
            .unwrap();
        assert_eq!(kept.password(), "secret");
        let cleared =
            Mqtt::from_form_keeping(&mqtt_form(&[("user", "u"), ("password", "")]), &saved)
                .unwrap();
        assert_eq!(cleared.password(), "");
    }
}
