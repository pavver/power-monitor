//! The battery's BMS: the one driver of the `bms` group this build has
//! (power_core::features), or none. The rest of the firmware sees `Bms`
//! and what `Source` gives; only the page's BMS screen knows the driver.
//!
//! A wired BMS (`wired`) talks through the BMS line, UART1.
//!
//! A new Bluetooth BMS: a module here behind its feature with a
//! `reader::Driver`, its arm in `Bms`, its `Kind` in power_core::bms and
//! its feature in power_core::features (with BMS_ADDRESS).

use std::sync::Arc;
use std::time::Duration;

use esp_idf_svc::hal::uart::UART1;

#[cfg(notifier)]
use power_core::battery::Reading;

use crate::settings::Settings;
use crate::status::Status;

#[cfg(feature = "bms-ant")]
mod ant;
#[cfg(feature = "bluetooth")]
mod ble;
#[cfg(feature = "bms-felicity")]
mod felicity;
#[cfg(any(feature = "bms-felicity", feature = "bms-probe"))]
mod felicity_search;
#[cfg(feature = "bms-jk")]
mod jk;
#[cfg(feature = "bms-probe")]
pub mod probe;
#[cfg(bms)]
pub mod reader;
#[cfg(wired_bms)]
mod wired;

/// Battery values this old still go into a message. A BMS streams them
/// about every second while connected; older ones mean the link is down.
#[cfg(notifier)]
pub const BMS_MAX_AGE: Duration = Duration::from_secs(60);

/// What every BMS driver gives the rest of the firmware.
pub trait Source {
    /// The last values read, if not older than `max_age`; never waits.
    /// `None` too while no BMS is chosen.
    #[cfg(notifier)]
    fn recent_reading(&self, max_age: Duration) -> Option<Reading>;

    /// For a firmware update: lets go of the BMS, and of the memory its
    /// link holds, within `limit`.
    fn stand_down(&self, limit: Duration);
}

#[cfg(feature = "bms-jk")]
pub type Bms = reader::Bms<jk::Jk>;
#[cfg(feature = "bms-ant")]
pub type Bms = reader::Bms<ant::Ant>;
#[cfg(feature = "bms-probe")]
pub type Bms = probe::Bms;
#[cfg(feature = "bms-felicity")]
pub type Bms = felicity::Bms;
#[cfg(wired_bms)]
pub type Bms = wired::Bms;
#[cfg(not(any(bms, wired_bms, feature = "bms-probe", feature = "bms-felicity")))]
pub type Bms = NoBms;

/// Starts the build's driver; a wired one takes the BMS line's UART.
#[cfg(bms)]
pub fn start(
    settings: &Arc<Settings>,
    status: &Arc<Status>,
    _: UART1<'static>,
) -> anyhow::Result<Bms> {
    Bms::start(settings.clone(), status.clone())
}

#[cfg(feature = "bms-probe")]
pub fn start(
    settings: &Arc<Settings>,
    status: &Arc<Status>,
    _: UART1<'static>,
) -> anyhow::Result<Bms> {
    probe::Bms::start(settings.clone(), status.clone())
}

#[cfg(feature = "bms-felicity")]
pub fn start(
    settings: &Arc<Settings>,
    status: &Arc<Status>,
    _: UART1<'static>,
) -> anyhow::Result<Bms> {
    felicity::Bms::start(settings.clone(), status.clone())
}

#[cfg(wired_bms)]
pub fn start(
    settings: &Arc<Settings>,
    status: &Arc<Status>,
    uart: UART1<'static>,
) -> anyhow::Result<Bms> {
    wired::Bms::start(uart, settings.clone(), status.clone())
}

#[cfg(not(any(bms, wired_bms, feature = "bms-probe", feature = "bms-felicity")))]
pub fn start(_: &Arc<Settings>, _: &Arc<Status>, _: UART1<'static>) -> anyhow::Result<Bms> {
    Ok(NoBms)
}

/// Whether a BMS is chosen: start-up waits for it (see
/// power_core::startup) and Home Assistant shows the charge.
#[cfg(bms)]
pub fn chosen(settings: &Settings) -> bool {
    settings.battery().is_some()
}

#[cfg(feature = "bms-felicity")]
pub fn chosen(settings: &Settings) -> bool {
    settings.felicity().is_some()
}

/// A wired BMS is chosen by the build: the wire.
#[cfg(wired_bms)]
pub fn chosen(_: &Settings) -> bool {
    true
}

#[cfg(not(any(bms, wired_bms, feature = "bms-felicity")))]
pub fn chosen(_: &Settings) -> bool {
    false
}

/// A build with no BMS driver: nothing is ever read.
#[cfg(not(any(bms, wired_bms, feature = "bms-probe", feature = "bms-felicity")))]
#[derive(Clone)]
pub struct NoBms;

#[cfg(not(any(bms, wired_bms, feature = "bms-probe", feature = "bms-felicity")))]
impl Source for NoBms {
    #[cfg(notifier)]
    fn recent_reading(&self, _: Duration) -> Option<Reading> {
        None
    }

    fn stand_down(&self, _: Duration) {}
}

/// The last reading for the page: its age and its values by name.
#[cfg(any(bms, feature = "bms-felicity", wired_bms))]
fn reading_view(
    kept: &Option<(std::time::Instant, power_core::battery::Reading)>,
) -> Option<serde_json::Value> {
    kept.as_ref().map(|(at, reading)| {
        serde_json::json!({
            "age_s": at.elapsed().as_secs(),
            "values": reading.values().into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        })
    })
}
