//! Which inverter answers on the inverter line (power_core::inverter_probe):
//! for the search build, which only names it, and the automatic one, which
//! then reads it.

use std::time::Duration;

use esp_idf_svc::hal::uart::UART2;
use power_core::inverter_probe::{self, Found, Model, ASKED, BAUD, UNIT};
use power_core::serial::Chip;

use crate::serial::Line;

/// Between the questions: Anenji wants 200 ms.
const GAP: Duration = Duration::from_millis(200);

/// Asks Deye's question through RS485, then Anenji's through RS232: what
/// answered, `Ok(None)` if something answered but not as a known
/// inverter, `Err` if nothing did.
pub fn find(uart: &mut UART2<'static>) -> Result<Option<Found>, String> {
    let [(deye_start, deye_count), (anenji_start, anenji_count)] = ASKED;
    let deye = ask(uart, Model::Deye3p.chip(), deye_start, deye_count);
    if let Some(found) = deye.as_deref().ok().and_then(inverter_probe::deye) {
        return Ok(Some(found));
    }
    std::thread::sleep(GAP);
    let anenji = ask(uart, Model::Anenji6k.chip(), anenji_start, anenji_count);
    if let Some(found) = anenji.as_deref().ok().and_then(inverter_probe::anenji) {
        return Ok(Some(found));
    }
    match (deye, anenji) {
        (Err(error), Err(_)) => Err(error),
        _ => Ok(None),
    }
}

/// One question through `chip`, its line open only while it is asked.
fn ask(uart: &mut UART2<'static>, chip: Chip, start: u16, count: u16) -> Result<Vec<u16>, String> {
    // SAFETY: the line, the only user of the UART, is dropped before the
    // next one opens.
    let uart = unsafe { uart.reborrow() };
    let mut line = Line::open(uart, chip, BAUD, "інвертор").map_err(|e| e.to_string())?;
    line.holding(UNIT, start, count)
}
