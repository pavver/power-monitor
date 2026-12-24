//! A BMS wired to the BMS line (UART1), asked every `POLL` by its
//! `Protocol`: the one of this build's feature, or with `bms-wired-auto`
//! whichever of them answers. That one is kept in NVS and asked first
//! after a restart; once it stays silent for `LOST` askings, all are
//! tried again. The line is open on one protocol's chip at a time;
//! nothing is chosen on the page, the wire chooses.

use std::sync::Arc;
use std::time::{Duration, Instant};

use esp_idf_svc::hal::uart::UART1;
use power_core::battery::{DeviceInfo, Reading};
use power_core::serial::{self, Chip};
use power_core::startup::Step;

use super::Source;
use crate::serial::Line;
use crate::settings::Settings;
use crate::status::Status;
use crate::watched::Watched;

/// About as often as a BMS on Bluetooth streams.
const POLL: Duration = Duration::from_secs(2);
/// Within this a BMS answers; most do within 100 ms.
const ANSWER: Duration = Duration::from_millis(500);
/// Askings in a row without an answer after which the BMS is gone: about
/// a minute and a half.
const LOST: u32 = 30;

/// What the protocol learned of the BMS and keeps between askings.
#[derive(Default, Clone)]
struct Found {
    /// The pack's address on a bus, once one answered.
    address: Option<u8>,
    /// Polls in a row that failed at that address.
    misses: u8,
    device: Option<DeviceInfo>,
    /// Device info was asked for: a bus master that does not answer it is
    /// not asked again every poll.
    #[cfg(any(feature = "bms-jk-rs485", feature = "bms-wired-auto"))]
    device_asked: bool,
}

/// Failed polls in a row before the bus is searched again: one damaged
/// reply (Felicity sends about one in ten) is no pack gone, and a search
/// costs seconds and may settle on another pack of the bus.
const FORGET_ADDRESS_AFTER: u8 = 5;

/// How a BMS is asked.
struct Protocol {
    model: &'static str,
    chip: Chip,
    baud: u32,
    ask: fn(&mut Line, &mut Found) -> Result<Reading, String>,
}

#[cfg(any(feature = "bms-ant-ttl", feature = "bms-wired-auto"))]
const ANT: Protocol = Protocol {
    model: "ANT",
    chip: serial::BMS_TTL,
    baud: 19_200,
    ask: ant,
};

#[cfg(any(feature = "bms-felicity-rs485", feature = "bms-wired-auto"))]
const FELICITY: Protocol = Protocol {
    model: "Felicity",
    chip: serial::BMS_RS485,
    baud: power_core::felicity_rs485::BAUD,
    ask: felicity,
};

#[cfg(any(feature = "bms-jk-rs485", feature = "bms-wired-auto"))]
const JK_PB: Protocol = Protocol {
    model: "JK-PB",
    chip: serial::BMS_RS485,
    baud: power_core::jk_pb::BAUD,
    ask: jk_pb,
};

/// The protocols this build tries, in this order.
#[cfg(feature = "bms-ant-ttl")]
const PROTOCOLS: &[Protocol] = &[ANT];
#[cfg(feature = "bms-felicity-rs485")]
const PROTOCOLS: &[Protocol] = &[FELICITY];
#[cfg(feature = "bms-jk-rs485")]
const PROTOCOLS: &[Protocol] = &[JK_PB];
/// Each at its own speed, so none takes another's question for its own.
#[cfg(feature = "bms-wired-auto")]
const PROTOCOLS: &[Protocol] = &[JK_PB, FELICITY, ANT];

/// ANT answers each status request once (power_core::ant).
#[cfg(any(feature = "bms-ant-ttl", feature = "bms-wired-auto"))]
fn ant(line: &mut Line, _: &mut Found) -> Result<Reading, String> {
    use power_core::ant;
    let frame = line.exchange(&ant::status_request(), ANSWER, |received| {
        Ok(ant::Assembler::default().push(received))
    })?;
    ant::reading(&frame).ok_or_else(|| "BMS надіслала кадр без даних".into())
}

/// A JK-PB at the address that answered, or the first of 1–15 that does;
/// its device info once, for its layout and the page.
#[cfg(any(feature = "bms-jk-rs485", feature = "bms-wired-auto"))]
fn jk_pb(line: &mut Line, found: &mut Found) -> Result<Reading, String> {
    use power_core::jk::{self, Frame, Layout};
    use power_core::jk_pb::{self, Ask, ADDRESSES};
    let mut ask = |address, what| {
        line.exchange(&jk_pb::request(address, what), ANSWER, |received| {
            Ok(jk_pb::frame(received))
        })
    };
    let (address, frame) = on_bus(found, ADDRESSES, |address| ask(address, Ask::CellInfo))?;
    if !std::mem::replace(&mut found.device_asked, true) {
        // The master of the bus may not say; the cells are read anyway.
        if let Ok(Frame::DeviceInfo(device)) = ask(address, Ask::DeviceInfo) {
            found.device = Some(device);
        }
    }
    let layout = found
        .device
        .as_ref()
        .map_or(Layout::Cells32, |device| device.layout());
    match frame {
        Frame::CellInfo(bytes) => {
            jk::reading(&bytes, layout).ok_or_else(|| "BMS надіслала пошкоджений кадр".into())
        }
        _ => Err("BMS відповіла не тим кадром".into()),
    }
}

/// A Felicity pack at the address that answered, or the first of 1–15
/// that does (power_core::felicity_rs485).
#[cfg(any(feature = "bms-felicity-rs485", feature = "bms-wired-auto"))]
fn felicity(line: &mut Line, found: &mut Found) -> Result<Reading, String> {
    use power_core::felicity_rs485::{self as felicity, ADDRESSES};
    let (_, words) = on_bus(found, ADDRESSES, |address| {
        line.exchange(&felicity::request(address), ANSWER, |received| {
            felicity::registers(address, received).map_err(|e| e.to_string())
        })
    })?;
    felicity::reading(&words).ok_or_else(|| "BMS надіслала неповні дані".into())
}

/// Asks the pack at the address that answered before, or each of
/// `addresses` until one does, and keeps that one.
#[cfg(any(
    feature = "bms-jk-rs485",
    feature = "bms-felicity-rs485",
    feature = "bms-wired-auto"
))]
fn on_bus<T>(
    found: &mut Found,
    addresses: std::ops::RangeInclusive<u8>,
    mut ask: impl FnMut(u8) -> Result<T, String>,
) -> Result<(u8, T), String> {
    let (from, to) = (*addresses.start(), *addresses.end());
    let answer = match found.address {
        Some(address) => (address, ask(address)?),
        None => addresses
            .into_iter()
            .find_map(|address| Some((address, ask(address).ok()?)))
            .ok_or_else(|| {
                format!(
                    "BMS не відповідає на адресах {from}–{to} (перевірте дроти, A/B і DIP-адресу)"
                )
            })?,
    };
    found.address = Some(answer.0);
    Ok(answer)
}

#[derive(Default)]
struct State {
    reading: Option<(Instant, Reading)>,
    /// Who is asked now: the BMS read, or the protocol tried.
    protocol: Option<&'static Protocol>,
    /// No protocol answered yet: all are being tried.
    searching: bool,
    found: Found,
    /// Why the last asking failed; `None` after one that worked.
    error: Option<String>,
}

#[derive(Clone)]
pub struct Bms {
    shared: Arc<Watched<State>>,
}

impl Bms {
    pub fn start(
        mut uart: UART1<'static>,
        settings: Arc<Settings>,
        status: Arc<Status>,
    ) -> anyhow::Result<Self> {
        Watched::spawn(
            "bms",
            |shared| Self { shared },
            move |bms| bms.run(&mut uart, &settings, &status),
        )
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let state = self.shared.lock();
        let reading = super::reading_view(&state.reading);
        let battery = state.protocol.filter(|_| !state.searching).map(|protocol| {
            let place = match state.found.address {
                Some(address) => format!("{}, адреса {address}", protocol.chip.name),
                None => protocol.chip.name.to_string(),
            };
            serde_json::json!({ "name": protocol.model, "address": place })
        });
        let linked = state.error.is_none() && state.reading.is_some();
        serde_json::json!({
            "wired": true,
            "battery": battery,
            "searching": state.searching,
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "device": state.found.device,
            "reading": reading,
            "scanning": false,
            "found": [],
        })
    }

    fn run(self, uart: &mut UART1<'static>, settings: &Settings, status: &Status) {
        let mut known = saved(settings);
        loop {
            let tried: Vec<&'static Protocol> = match known {
                Some(protocol) => vec![protocol],
                None => PROTOCOLS.iter().collect(),
            };
            self.shared
                .update(|state| state.searching = known.is_none());
            let mut answered = None;
            for protocol in tried {
                // SAFETY: the line, the only user of the UART, closes
                // before the next one opens.
                let uart = unsafe { uart.reborrow() };
                if self.serve(uart, protocol, known.is_some(), status) {
                    answered = Some(protocol);
                    break;
                }
            }
            let name = |protocol: Option<&Protocol>| protocol.map(|p| p.model);
            if answered.is_some() && name(answered) != name(known) {
                save(settings, answered);
            }
            known = answered;
            if known.is_none() {
                std::thread::sleep(POLL);
            }
        }
    }

    /// Asks through `protocol` while it answers; gives up after the first
    /// silence, or after `LOST` when it was the known one (`patient`).
    /// Whether it ever answered.
    fn serve(
        &self,
        uart: UART1<'_>,
        protocol: &'static Protocol,
        patient: bool,
        status: &Status,
    ) -> bool {
        let mut line = match Line::open(uart, protocol.chip, protocol.baud, "BMS") {
            Ok(line) => line,
            Err(error) => {
                self.shared
                    .update(|state| state.error = Some(error.to_string()));
                return false;
            }
        };
        // Nothing found through another protocol, or before giving up, holds.
        self.shared.update(|state| state.found = Found::default());
        let (mut answered, mut misses) = (false, 0);
        loop {
            // A copy: the page goes on seeing the pack while it is asked.
            let mut found = self.shared.lock().found.clone();
            let outcome = (protocol.ask)(&mut line, &mut found);
            let read = outcome.is_ok();
            self.shared
                .update(|state| state.took(protocol, found, outcome));
            if read {
                status.startup().done(Step::Bms);
                (answered, misses) = (true, 0);
            } else {
                misses += 1;
                if misses >= if answered || patient { LOST } else { 1 } {
                    return answered;
                }
            }
            std::thread::sleep(POLL);
        }
    }
}

impl State {
    fn took(
        &mut self,
        protocol: &'static Protocol,
        found: Found,
        outcome: Result<Reading, String>,
    ) {
        self.protocol = Some(protocol);
        self.found = found;
        match outcome {
            Ok(reading) => {
                self.reading = Some((Instant::now(), reading));
                self.searching = false;
                self.error = None;
                self.found.misses = 0;
            }
            Err(error) => {
                // A pack moved or gone: look along the bus again.
                self.found.misses = self.found.misses.saturating_add(1);
                if self.found.misses >= FORGET_ADDRESS_AFTER {
                    // Whatever answers next may be another pack: its
                    // device info is asked again.
                    self.found = Found::default();
                }
                self.error = Some(error);
            }
        }
    }
}

/// The protocol that answered before a restart.
#[cfg(feature = "bms-wired-auto")]
fn saved(settings: &Settings) -> Option<&'static Protocol> {
    let name = settings.wired_bms()?;
    PROTOCOLS.iter().find(|protocol| protocol.model == name)
}

#[cfg(feature = "bms-wired-auto")]
fn save(settings: &Settings, protocol: Option<&'static Protocol>) {
    if let Some(protocol) = protocol {
        if let Err(e) = settings.save_wired_bms(protocol.model) {
            log::warn!("bms: the protocol found not kept: {e}");
        }
    }
}

/// A build of one protocol knows it.
#[cfg(not(feature = "bms-wired-auto"))]
fn saved(_: &Settings) -> Option<&'static Protocol> {
    PROTOCOLS.first()
}

#[cfg(not(feature = "bms-wired-auto"))]
fn save(_: &Settings, _: Option<&'static Protocol>) {}

impl Source for Bms {
    #[cfg(notifier)]
    fn recent_reading(&self, max_age: Duration) -> Option<Reading> {
        let state = self.shared.lock();
        crate::watched::fresh(&state.reading, max_age)
    }

    /// A wire holds no radio and little memory: nothing to let go of.
    fn stand_down(&self, _: Duration) {}
}
