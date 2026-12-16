//! The RS485 line (the `uart` base): UART2 through a transceiver that
//! turns itself round (no direction pin), 9600 baud 8N1, the way Deye and
//! most inverters talk. One owner asks and waits for the answer.

use std::time::{Duration, Instant};

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::uart::{config, UartDriver, UART2};
use esp_idf_svc::hal::units::Hertz;

use crate::pins::Rs485;

const BAUD: u32 = 9600;
/// The longest silence inside an answer before it is given up on.
const READ_WAIT: Duration = Duration::from_millis(100);

pub struct Bus {
    uart: UartDriver<'static>,
}

impl Bus {
    pub fn open(uart: UART2<'static>, (tx, rx): Rs485) -> anyhow::Result<Self> {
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
                    "немає відповіді по RS485 (перевірте A/B і адресу)".into()
                } else {
                    "відповідь по RS485 обірвалась".into()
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
