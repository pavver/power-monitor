//! What one device's firmware is built with: the environment variables
//! `flash.sh` passes to the build. The support server keeps them per device
//! and hands them out; the firmware's build script checks them.

use crate::features::Set;
use crate::pack::Pack;
use crate::pins::{self, Pins};
use crate::preset::Preset;
use crate::remote::{Identity, Server};
use crate::settings::Divider;

/// One device's build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// The support server the device calls.
    pub server: Server,
    /// Who the device is to that server; built in, so a wipe keeps it.
    pub identity: Identity,
    /// `None`: the one on sheet 1.
    pub divider: Option<Divider>,
    /// Input 2 is wired.
    pub mains2: bool,
    /// The board's pins; the breadboard's are left out.
    pub pins: Pins,
    /// The pack the charge is estimated for without a BMS, until the owner
    /// chooses on the page; `None`: no estimate.
    pub pack: Option<Pack>,
    /// The settings built in for whoever installs it.
    pub preset: Preset,
    /// What the image has (power_core::features).
    pub features: Set,
}

/// The variables of the board a build may be given; with the preset's
/// (`preset::VARIABLES`), all a script accepts.
pub const VARIABLES: [&str; 12] = [
    "REMOTE_SERVER",
    "DEVICE_ID",
    "DEVICE_SECRET",
    "FEATURES",
    "DIVIDER_TOP_OHM",
    "DIVIDER_BOTTOM_OHM",
    "PACK_CHEMISTRY",
    "PACK_CELLS",
    "MAINS2",
    pins::VARIABLES[0],
    pins::VARIABLES[1],
    pins::VARIABLES[2],
];

impl Build {
    /// Each variable with its value, in `VARIABLES` order, then the preset's; the ones left at
    /// their default are left out: every feature, and with no remote
    /// support the server and the identity, which the image would refuse.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let mut env = Vec::new();
        if self.features.has("remote") {
            env.push(("REMOTE_SERVER", self.server.as_str().to_string()));
            env.push(("DEVICE_ID", self.identity.id.clone()));
            env.push(("DEVICE_SECRET", self.identity.secret.clone()));
        }
        if self.features != Set::full() {
            env.push(("FEATURES", self.features.list()));
        }
        if let Some(divider) = self.divider {
            env.push(("DIVIDER_TOP_OHM", divider.top_ohm().to_string()));
            env.push(("DIVIDER_BOTTOM_OHM", divider.bottom_ohm().to_string()));
        }
        if let Some(pack) = self.pack {
            env.extend(pack.env());
        }
        if self.mains2 {
            env.push(("MAINS2", "1".to_string()));
        }
        if self.pins != Pins::BREADBOARD {
            env.extend(self.pins.env());
        }
        env.extend(self.preset.env());
        env
    }

    /// The line that builds this device's OTA image, ready to paste.
    pub fn command(&self) -> String {
        let vars: Vec<String> = self
            .env()
            .into_iter()
            .map(|(name, value)| format!("{name}={}", shell_word(&value)))
            .collect();
        format!("{} ./flash.sh --image", vars.join(" "))
    }
}

/// The identity a build brings, from `DEVICE_ID` and `DEVICE_SECRET`: both,
/// or neither for a board that makes its own.
pub fn built_in_identity(
    id: Option<&str>,
    secret: Option<&str>,
) -> Result<Option<Identity>, &'static str> {
    match (id, secret) {
        (None, None) => Ok(None),
        (Some(id), Some(secret)) => {
            Identity::from_form(&crate::form::encode(&[("id", id), ("secret", secret)]))
                .map(Some)
                .ok_or("DEVICE_ID — 16 шістнадцяткових символів, DEVICE_SECRET — 32")
        }
        _ => Err("задайте обидва: DEVICE_ID і DEVICE_SECRET"),
    }
}

/// `value` as one shell word: bare when it is plainly safe, else quoted.
fn shell_word(value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b));
    if plain {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(divider: Option<Divider>, mains2: bool) -> Build {
        Build {
            server: Server::parse("https://iot.example.com").unwrap(),
            identity: Identity {
                id: "0123456789abcdef".into(),
                secret: "f".repeat(32),
            },
            divider,
            mains2,
            pins: Pins::BREADBOARD,
            pack: None,
            preset: Preset::default(),
            features: Set::full(),
        }
    }

    #[test]
    fn a_build_with_other_features_says_which_and_without_support_has_no_server() {
        let env = Build {
            features: Set::parse("mqtt").unwrap(),
            ..build(None, false)
        }
        .env();
        assert_eq!(env, [("FEATURES", "mqtt".to_string())]);
        assert!(env.iter().all(|(name, _)| VARIABLES.contains(name)));
        let with_support = Build {
            features: Set::parse("remote").unwrap(),
            ..build(None, false)
        }
        .env();
        let names: Vec<_> = with_support.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            ["REMOTE_SERVER", "DEVICE_ID", "DEVICE_SECRET", "FEATURES"]
        );
    }

    #[test]
    fn a_pack_comes_after_the_divider() {
        let divider = Divider::built_in(Some("268600"), Some("10000")).unwrap();
        let pack = Pack::built_in(Some("lifepo4"), Some("16")).unwrap();
        let env = Build {
            pack,
            ..build(Some(divider), false)
        }
        .env();
        assert_eq!(
            env[5..],
            [
                ("PACK_CHEMISTRY", "lifepo4".to_string()),
                ("PACK_CELLS", "16".to_string())
            ]
        );
        assert!(env.iter().all(|(name, _)| VARIABLES.contains(name)));
    }

    #[test]
    fn other_pins_come_after_input_2_and_the_breadboards_stay_out() {
        let env = Build {
            pins: Pins::new(13, 35, 36).unwrap(),
            ..build(None, true)
        }
        .env();
        assert_eq!(
            env[3..],
            [
                ("MAINS2", "1".to_string()),
                ("PIN_MAINS1", "13".to_string()),
                ("PIN_MAINS2", "35".to_string()),
                ("PIN_BATTERY", "36".to_string())
            ]
        );
        assert!(env.iter().all(|(name, _)| VARIABLES.contains(name)));
        assert!(build(None, true)
            .env()
            .iter()
            .all(|(name, _)| !name.starts_with("PIN_")));
    }

    #[test]
    fn the_least_a_build_carries_is_the_server_and_the_identity() {
        let names: Vec<_> = build(None, false)
            .env()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["REMOTE_SERVER", "DEVICE_ID", "DEVICE_SECRET"]);
    }

    #[test]
    fn a_divider_and_input_2_come_along_when_set() {
        let divider = Divider::built_in(Some("268600"), Some("10000")).unwrap();
        let env = build(Some(divider), true).env();
        assert_eq!(
            env[3..],
            [
                ("DIVIDER_TOP_OHM", "268600".to_string()),
                ("DIVIDER_BOTTOM_OHM", "10000".to_string()),
                ("MAINS2", "1".to_string())
            ]
        );
        assert!(env.iter().all(|(name, _)| VARIABLES.contains(name)));
    }

    #[test]
    fn a_preset_comes_after_the_boards_variables() {
        let preset = Preset::from_vars(|name| match name {
            "WIFI_SSID" => Some("home"),
            "TIME_ZONE" => Some("UTC0"),
            _ => None,
        })
        .unwrap();
        let env = Build {
            preset,
            ..build(None, false)
        }
        .env();
        assert_eq!(
            env[3..],
            [
                ("WIFI_SSID", "home".to_string()),
                ("TIME_ZONE", "UTC0".to_string())
            ]
        );
        assert!(env
            .iter()
            .all(|(name, _)| crate::preset::VARIABLES.contains(name) || VARIABLES.contains(name)));
    }

    #[test]
    fn the_command_builds_the_image_with_every_variable() {
        assert_eq!(
            build(None, true).command(),
            format!("REMOTE_SERVER=https://iot.example.com DEVICE_ID=0123456789abcdef DEVICE_SECRET={} MAINS2=1 ./flash.sh --image", "f".repeat(32))
        );
    }

    #[test]
    fn a_value_the_shell_would_split_is_quoted() {
        assert_eq!(
            shell_word("https://a.example.com/x"),
            "https://a.example.com/x"
        );
        assert_eq!(shell_word("a b"), "'a b'");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
        assert_eq!(shell_word("$HOME"), "'$HOME'");
    }

    #[test]
    fn a_built_in_identity_needs_both_halves_in_shape() {
        assert_eq!(built_in_identity(None, None), Ok(None));
        let secret = "a".repeat(32);
        assert_eq!(
            built_in_identity(Some("0123456789abcdef"), Some(&secret))
                .unwrap()
                .unwrap()
                .id,
            "0123456789abcdef"
        );
        assert!(built_in_identity(Some("0123456789abcdef"), None).is_err());
        assert!(built_in_identity(Some("xyz"), Some(&secret)).is_err());
        assert!(built_in_identity(Some("0123456789abcdef"), Some("short")).is_err());
    }
}
