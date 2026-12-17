//! A BMS wired to the BMS line (UART1): the one of this build's features
//! (`Protocol`), asked every `POLL`. The line stays open on the protocol's
//! chip; nothing is chosen on the page, the wire chooses.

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

/// What the protocol learned of the BMS and keeps between askings.
#[derive(Default)]
struct Found {
    /// The pack's address on a bus, once one answered.
    address: Option<u8>,
    device: Option<DeviceInfo>,
}

/// How this build's BMS is asked.
struct Protocol {
    model: &'static str,
    chip: Chip,
    baud: u32,
    ask: fn(&mut Line, &mut Found) -> Result<Reading, String>,
}

#[cfg(feature = "bms-ant-ttl")]
const PROTOCOL: Protocol = Protocol {
    model: "ANT",
    chip: serial::BMS_TTL,
    baud: 19_200,
    ask: ant,
};

#[cfg(feature = "bms-felicity-rs485")]
const PROTOCOL: Protocol = Protocol {
    model: "Felicity",
    chip: serial::BMS_RS485,
    baud: power_core::felicity_rs485::BAUD,
    ask: felicity,
};

#[cfg(feature = "bms-jk-rs485")]
const PROTOCOL: Protocol = Protocol {
    model: "JK-PB",
    chip: serial::BMS_RS485,
    baud: power_core::jk_pb::BAUD,
    ask: jk_pb,
};

/// ANT answers each status request once (power_core::ant).
#[cfg(feature = "bms-ant-ttl")]
fn ant(line: &mut Line, _: &mut Found) -> Result<Reading, String> {
    use power_core::ant;
    let frame = line.exchange(&ant::status_request(), ANSWER, |received| {
        Ok(ant::Assembler::default().push(received))
    })?;
    ant::reading(&frame).ok_or_else(|| "BMS надіслала кадр без даних".into())
}

/// A JK-PB at the address that answered, or the first of 1–15 that does;
/// its device info once, for its layout and the page.
#[cfg(feature = "bms-jk-rs485")]
fn jk_pb(line: &mut Line, found: &mut Found) -> Result<Reading, String> {
    use power_core::jk::{self, Frame, Layout};
    use power_core::jk_pb::{self, Ask, ADDRESSES};
    let mut ask = |address, what| {
        line.exchange(&jk_pb::request(address, what), ANSWER, |received| {
            Ok(jk_pb::frame(received))
        })
    };
    let (address, frame) = on_bus(found, ADDRESSES, |address| ask(address, Ask::CellInfo))?;
    if found.device.is_none() {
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
        Frame::CellInfo(bytes) => Ok(jk::reading(&bytes, layout)),
        _ => Err("BMS відповіла не тим кадром".into()),
    }
}

/// A Felicity pack at the address that answered, or the first of 1–15
/// that does (power_core::felicity_rs485).
#[cfg(feature = "bms-felicity-rs485")]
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
#[cfg(any(feature = "bms-jk-rs485", feature = "bms-felicity-rs485"))]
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
        uart: UART1<'static>,
        _: Arc<Settings>,
        status: Arc<Status>,
    ) -> anyhow::Result<Self> {
        let line = Line::open(uart, PROTOCOL.chip, PROTOCOL.baud, "BMS")?;
        Watched::spawn(
            "bms",
            |shared| Self { shared },
            move |bms| bms.run(line, &status),
        )
    }

    /// What the page shows.
    pub fn view(&self) -> serde_json::Value {
        let state = self.shared.lock();
        let reading = state.reading.as_ref().map(|(at, reading)| {
            serde_json::json!({
                "age_s": at.elapsed().as_secs(),
                "values": reading.values().into_iter().collect::<std::collections::BTreeMap<_, _>>(),
            })
        });
        let place = match state.found.address {
            Some(address) => format!("{}, адреса {address}", PROTOCOL.chip.name),
            None => PROTOCOL.chip.name.to_string(),
        };
        let linked = state.error.is_none() && state.reading.is_some();
        serde_json::json!({
            "wired": true,
            "battery": { "name": PROTOCOL.model, "address": place },
            "link": if linked { "connected" } else if state.error.is_some() { "failed" } else { "connecting" },
            "error": state.error,
            "device": state.found.device,
            "reading": reading,
            "scanning": false,
            "found": [],
        })
    }

    fn run(self, mut line: Line<'static>, status: &Status) {
        loop {
            let mut found = std::mem::take(&mut self.shared.lock().found);
            let outcome = (PROTOCOL.ask)(&mut line, &mut found);
            let read = outcome.is_ok();
            self.shared.update(|state| {
                state.found = found;
                match outcome {
                    Ok(reading) => {
                        state.reading = Some((Instant::now(), reading));
                        state.error = None;
                    }
                    Err(error) => {
                        // A pack moved or gone: look along the bus again.
                        state.found.address = None;
                        state.error = Some(error);
                    }
                }
            });
            if read {
                status.startup().done(Step::Bms);
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Source for Bms {
    #[cfg(notifier)]
    fn recent_reading(&self, max_age: Duration) -> Option<Reading> {
        let state = self.shared.lock();
        let (at, reading) = state.reading.as_ref()?;
        (at.elapsed() <= max_age).then(|| reading.clone())
    }

    /// A wire holds no radio and little memory: nothing to let go of.
    fn stand_down(&self, _: Duration) {}
}
