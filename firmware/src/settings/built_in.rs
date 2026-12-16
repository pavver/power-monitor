//! What the build put into the image for new devices and after a factory
//! reset: the support server and identity, the divider, the pack, the
//! input 2 wiring, the page password and the preset (Wi-Fi, bot, MQTT,
//! time zone).

use power_core::auth::PasswordHash;
use power_core::pack::Pack;
use power_core::preset::Preset;
#[cfg(feature = "remote")]
use power_core::remote::{Identity, RemoteSettings};
use power_core::settings::Divider;

/// `REMOTE_SERVER=https://… cargo build` makes new devices call that
/// server for remote support; without it support starts switched off.
#[cfg(feature = "remote")]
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
#[cfg(feature = "remote")]
const BUILT_IN_IDENTITY: [Option<&str>; 2] =
    [option_env!("DEVICE_ID"), option_env!("DEVICE_SECRET")];
/// `MAINS2=1 cargo build`: input 2 is wired on this board, watched until
/// the owner says otherwise.
pub(super) const BUILT_IN_MAINS2: bool = cfg!(mains2);

#[cfg(feature = "remote")]
pub(super) fn built_in_identity() -> Option<Identity> {
    let [id, secret] = BUILT_IN_IDENTITY;
    power_core::build::built_in_identity(id, secret)
        .ok()
        .flatten()
}

#[cfg(feature = "remote")]
pub(super) fn built_in_remote() -> RemoteSettings {
    RemoteSettings::factory(BUILT_IN_SERVER)
}

/// The settings built in for this device (see `power_core::preset`); a
/// broken one was refused by the build, so it never comes up here.
pub(super) fn built_in_preset() -> Preset {
    Preset::from_vars(built_in).unwrap_or_default()
}

/// Each preset variable with the value the build gave it. The page
/// password is built in only as its hash (see `built_in_password`).
macro_rules! built_in_vars {
    ($($name:literal),*) => { [$(($name, option_env!($name))),*] };
}
const BUILT_IN: [(&str, Option<&str>); 13] = built_in_vars!(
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
    "MQTT_PASSWORD",
    "BMS_ADDRESS",
    "BMS_NAME"
);

fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN
        .iter()
        .find(|(built, _)| *built == name)
        .and_then(|(_, value)| *value)
}

/// The page password the build brings, hashed by the build script.
pub(super) fn built_in_password() -> Option<PasswordHash> {
    PasswordHash::from_stored(env!("PAGE_PASSWORD_HASH"))
}

pub(super) fn built_in_pack() -> Option<Pack> {
    let [chemistry, cells] = BUILT_IN_PACK;
    Pack::built_in(chemistry, cells).ok().flatten()
}

pub(super) fn built_in_divider() -> Divider {
    let [top, bottom] = BUILT_IN_DIVIDER;
    Divider::built_in(top, bottom).unwrap_or(Divider::SHEET_1)
}
