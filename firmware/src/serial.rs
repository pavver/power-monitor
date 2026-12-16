//! The serial line to an inverter (the `uart` base): UART2 at 9600 baud
//! 8N1, through an RS485 transceiver that turns itself round (no direction
//! pin; Deye) or an RS232 one (MAX3232; Anenji). One owner asks and waits
//! for the answer.

use std::time::{Duration, Instant};

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::uart::{config, UartDriver, UART2};
use esp_idf_svc::hal::units::Hertz;

use crate::pins::Serial;

const BAUD: u32 = 9600;
/// The longest silence inside an answer before it is given up on.
const READ_WAIT: Duration = Duration::from_millis(100);

pub struct Line {
    uart: UartDriver<'static>,
}

impl Line {
    pub fn open(uart: UART2<'static>, (tx, rx): Serial) -> anyhow::Result<Self> {
        let config = config::Config::new().baudrate(Hertz(BAUD));
        let uart = UartDriver::new(
            uart,
            tx,
            rx,
            Option::<AnyIOPin>::None,
            Option::<AnyIOPin>::None,
            &config,
        )?;
        Ok(Self { uart })
    }

    /// Sends `request` and reads until `answer` makes something of what
    /// came (`Ok(None)`: more is due), within `within`.
    pub fn exchange<T>(
        &mut self,
        request: &[u8],
        within: Duration,
        mut answer: impl FnMut(&[u8]) -> Result<Option<T>, String>,
    ) -> Result<T, String> {
        // What a late answer to an earlier request left is not this one's.
        let _ = self.uart.clear_rx();
        self.uart.write(request).map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut received = Vec::new();
        let mut chunk = [0; 64];
        loop {
            if let Some(done) = answer(&received)? {
                return Ok(done);
            }
            if started.elapsed() >= within {
                return Err(if received.is_empty() {
                    "інвертор не відповідає (перевірте дроти й адресу)".into()
                } else {
                    "відповідь інвертора обірвалась".into()
                });
            }
            let wait = TickType::from(READ_WAIT).ticks();
            // The driver says a silent wait as a timeout, not as no bytes.
            let read = match self.uart.read(&mut chunk, wait) {
                Ok(read) => read,
                Err(e) if e.code() == esp_idf_svc::sys::ESP_ERR_TIMEOUT => 0,
                Err(e) => return Err(e.to_string()),
            };
            received.extend_from_slice(&chunk[..read]);
        }
    }
}
