//! Mains power monitor: watches 220 V through an optocoupler (GPIO4 on the
//! breadboard and the KiCad board; other boards choose, see `pins`) and,
//! when it is watched, a second one (GPIO27) and reports every change to Telegram. Without saved Wi-Fi (or when the saved
//! network is unreachable at start-up) the device opens a setup access point
//! with a captive portal that walks through Wi-Fi and bot setup; afterwards
//! the same page is a dashboard.

mod battery;
mod clock;
mod crash;
#[cfg(all(inverter, not(feature = "inverter-probe")))]
mod inverter;
#[cfg(feature = "inverter-probe")]
#[path = "inverter_probe.rs"]
mod inverter;
#[cfg(any(feature = "inverter-probe", feature = "inverter-auto"))]
mod inverter_search;
mod locks;
#[cfg(feature = "mqtt")]
mod mqtt;
mod network;
#[cfg(notifier)]
mod notifier;
mod ota;
mod pins;
#[cfg(feature = "remote")]
mod remote;
mod sensor;
#[cfg(feature = "uart")]
mod serial;
mod settings;
mod startup;
mod status;
mod system;
mod tasks;
#[cfg(feature = "telegram")]
mod telegram;
mod voltmeter;
mod watchdog;
#[cfg(any(feature = "bluetooth", feature = "bms-felicity", inverter, wired_bms))]
mod watched;
mod web;

use power_core::startup::{Plan, Step};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::adc::ADC1;
use esp_idf_svc::hal::gpio::Pins;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::reset::ResetReason;
use esp_idf_svc::hal::uart::{UART1, UART2};
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use power_core::api::Link;
use power_core::power::{Kept, Line};
use power_core::probation::Health;
use power_core::reset::{self, BootAction, Start, QUICK_BOOT_MS};

use crate::settings::Settings;
use crate::status::Status;

// The image header: version from build.rs, date and time of this build.
// ESP-IDF's own stamp is only refreshed when ESP-IDF itself is rebuilt.
// `true`: date and time each in their own field (the macro cannot tell
// `()` from `{}`, so only the explicit argument picks the fixed layout).
esp_idf_svc::sys::esp_app_desc!(true);

fn main() {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    log_last_crash();
    tasks::record_panics();
    // ESP-IDF drops what `main` returns: a failed start would leave the
    // device idle for good, no watchdog, no panel, a new image never
    // rolled back. A restart, its reason in the crash record, instead.
    if let Err(error) = start() {
        tasks::abort_with(&format!("start-up: {error:#}"));
    }
}

/// Everything the device runs, started; the work goes on in other threads.
fn start() -> anyhow::Result<()> {
    let peripherals = Peripherals::take()?;
    let sys_loop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?;
    let (settings, status) = load(&nvs)?;
    let (bms, voltmeter, notices, inverter) = watch(
        peripherals.pins,
        peripherals.adc1,
        (peripherals.uart1, peripherals.uart2),
        &settings,
        &status,
    )?;
    #[cfg(not(inverter))]
    let () = inverter;
    let network = network::start(
        peripherals.modem,
        sys_loop,
        nvs,
        settings.clone(),
        status.clone(),
        notices,
    )?;
    watchdog::start(settings.clone(), status.clone())?;
    #[cfg(any(feature = "bms-felicity", feature = "bms-probe"))]
    bms.attach(network.clone());
    #[cfg(feature = "remote")]
    let remote = support(&settings, &status)?;
    #[cfg(not(feature = "remote"))]
    probation(&settings, &status)?;
    let server = web::start(
        settings,
        status,
        network,
        bms,
        voltmeter,
        #[cfg(inverter)]
        inverter,
        #[cfg(feature = "remote")]
        remote,
    )?;

    // The work happens in other threads. Returning ends this task and frees
    // its 16 KB stack, which TLS needs while Bluetooth holds its share; the
    // server lives on, never dropped.
    std::mem::forget(server);
    Ok(())
}

/// The crash that ended the previous run, if one did: into the log, while
/// the panel keeps it for /api/system.
fn log_last_crash() {
    if let Some(crash) = crash::take() {
        log::warn!("crashed before this start: {crash}");
    }
}

/// Remote support, and the probation of a freshly updated image, which
/// watches it among the rest.
#[cfg(feature = "remote")]
fn support(settings: &Arc<Settings>, status: &Arc<Status>) -> anyhow::Result<remote::Remote> {
    let remote = remote::Remote::start(settings.clone(), status.clone())?;
    ota::probation({
        let (settings, status, remote) = (settings.clone(), status.clone(), remote.clone());
        move || {
            let server = settings.remote().active_server().map(|_| remote.reached());
            health(&settings, &status, server)
        }
    })?;
    Ok(remote)
}

/// The probation of a freshly updated image, in a build with no remote
/// support: being on the home network proves it.
#[cfg(not(feature = "remote"))]
fn probation(settings: &Arc<Settings>, status: &Arc<Status>) -> anyhow::Result<()> {
    let (settings, status) = (settings.clone(), status.clone());
    ota::probation(move || health(&settings, &status, None))
}

/// The saved settings, and the status the panel starts from.
fn load(nvs: &EspDefaultNvsPartition) -> anyhow::Result<(Arc<Settings>, Arc<Status>)> {
    let settings = Arc::new(Settings::load(nvs.clone())?);
    clock::apply(&settings.time_zone());
    count_quick_boot(&settings)?;
    let status = Arc::new(Status::new(ota::running()));
    #[cfg(feature = "telegram")]
    status.set_telegram(telegram_at_start(&settings));
    status.startup().set_plan(Plan {
        bms: battery::chosen(&settings),
        server: remote_on(&settings),
    });
    if settings.wifi().is_none() {
        // No network to join: the setup access point is the next thing.
        status.startup().done(Step::Wifi);
    }
    Ok((settings, status))
}

/// The inverter, in a build with one.
#[cfg(inverter)]
type Inverter = inverter::Inverter;
#[cfg(not(inverter))]
type Inverter = ();

/// Starts what watches the mains, the battery and the inverter, and the
/// notifier that tells of it (UART1 is the BMS line's, UART2 the
/// inverter's); returns the notices' sender for the
/// network's own.
fn watch(
    pins: Pins,
    adc1: ADC1<'static>,
    (uart1, uart2): (UART1<'static>, UART2<'static>),
    settings: &Arc<Settings>,
    status: &Arc<Status>,
) -> anyhow::Result<(
    battery::Bms,
    voltmeter::Voltmeter,
    mpsc::Sender<power_core::message::Notice>,
    Inverter,
)> {
    let bms = battery::start(settings, status, uart1)?;
    let (mains1, mains2, battery) = pins::take(pins);
    #[cfg(inverter)]
    let inverter = inverter::Inverter::start(uart2, settings.clone())?;
    #[cfg(not(inverter))]
    let _ = uart2;
    #[cfg(not(inverter))]
    let inverter = ();
    let voltmeter = voltmeter::Voltmeter::new(adc1, battery, settings.clone())?;
    let (notices, inbox) = mpsc::channel();
    let kept = kept_power(settings)?;
    sensor::spawn(
        (mains1, mains2),
        notices.clone(),
        status.clone(),
        kept,
        settings.mains2(),
    )?;
    // Nothing to tell: the notices are dropped as they come.
    #[cfg(not(notifier))]
    drop(inbox);
    #[cfg(notifier)]
    notifier::spawn(
        inbox,
        settings.clone(),
        status.clone(),
        bms.clone(),
        voltmeter.clone(),
        #[cfg(inverter)]
        inverter.clone(),
        kept,
    )?;
    Ok((bms, voltmeter, notices, inverter))
}

/// What the panel says of Telegram before anything is sent.
#[cfg(feature = "telegram")]
fn telegram_at_start(settings: &Settings) -> &'static str {
    if settings.bot().is_some() {
        "очікує подій"
    } else {
        "бот не налаштовано"
    }
}

/// Remote support is on and has a server to call.
#[cfg(feature = "remote")]
fn remote_on(settings: &Settings) -> bool {
    settings.remote().active_server().is_some()
}

#[cfg(not(feature = "remote"))]
fn remote_on(_: &Settings) -> bool {
    false
}

/// What a freshly updated image shows on probation (see ota::probation).
/// `server`: whether the support server answered, `None` with no support on.
fn health(settings: &Settings, status: &Status, server: Option<bool>) -> Health {
    Health {
        wifi_saved: settings.wifi().is_some(),
        remote_on: server.is_some(),
        linked: matches!(status.link(), Link::Connected { .. }),
        server_reached: server.unwrap_or(false),
        setup_ap_up: status.setup_ap_open(),
    }
}

/// The power states a planned restart kept. Only a software restart counts:
/// a crash in the moment between keeping them and restarting is announced.
/// A second input no longer watched has no state.
fn kept_power(settings: &Settings) -> anyhow::Result<Kept> {
    let planned = ResetReason::get() == ResetReason::Software;
    let take = |line| Ok::<_, anyhow::Error>(settings.take_kept_power(line)?.filter(|_| planned));
    let mains2 = take(Line::Mains2)?.filter(|_| settings.mains2());
    Ok(Kept {
        mains: take(Line::Mains)?,
        mains2,
    })
}

/// What this build has, as build.rs found it (power_core::features).
pub fn features() -> Vec<&'static str> {
    env!("FEATURES")
        .split(',')
        .filter(|id| !id.is_empty())
        .collect()
}

/// Hardware random bytes; true random once the radio is running.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    // SAFETY: writes exactly `bytes.len()` bytes into the buffer.
    unsafe { esp_idf_svc::sys::esp_fill_random(bytes.as_mut_ptr().cast(), bytes.len()) };
    bytes
}

/// The factory MAC burnt into eFuse: the same for this board whatever is
/// flashed or wiped.
pub fn mac() -> [u8; 6] {
    let mut mac = [0u8; 6];
    // SAFETY: writes exactly 6 bytes; it fails only on a blank eFuse, which
    // leaves zeros (the id is then the same for every such board, still valid).
    unsafe { esp_idf_svc::sys::esp_efuse_mac_get_default(mac.as_mut_ptr()) };
    mac
}

/// Five power cycles in a row, each within 10 s of start-up, open the
/// setup network for half an hour instead of joining the saved one: the
/// way in for an installer when the router changed. Nothing is erased.
/// Only real power-ons count; brownouts and crashes leave the count alone.
fn count_quick_boot(settings: &Arc<Settings>) -> anyhow::Result<()> {
    let reason = ResetReason::get();
    let start = if reason == ResetReason::PowerOn {
        Start::PowerOn
    } else {
        Start::Other
    };
    match reset::on_boot(settings.quick_boots(), start) {
        BootAction::OpenSetup => {
            log::warn!(
                "{} quick start-ups in a row: the setup network first",
                reset::QUICK_BOOTS_FOR_SETUP
            );
            settings.set_quick_boots(0)?;
            network::ask_for_setup();
        }
        BootAction::Count(count) => {
            log::info!("quick start-up {count} of {}", reset::QUICK_BOOTS_FOR_SETUP);
            settings.set_quick_boots(count)?;
        }
        BootAction::Keep => log::warn!("started after {reason:?}, not a power-on: not counted"),
    }
    let settings = settings.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(QUICK_BOOT_MS));
        if let Err(error) = settings.set_quick_boots(0) {
            log::error!("clearing quick start-ups: {error}");
        }
    });
    Ok(())
}
