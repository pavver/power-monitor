//! The serial line to an inverter (the `uart` base): UART2 at 9600 baud
//! 8N1, through an RS485 transceiver that turns itself round (no direction
//! pin; Deye) or an RS232 one (MAX3232; Anenji). One owner asks for
//! holding registers (Modbus RTU) and waits for the answer.

use std::time::{Duration, Instant};

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::uart::{config, UartDriver, UART2};
use esp_idf_svc::hal::units::Hertz;

use power_core::modbus;

use crate::pins::Serial;

const BAUD: u32 = 9600;
/// The inverter's Modbus address as it comes from the factory.
const UNIT: u8 = 1;
/// A block of 40 registers takes about 0.1 s at 9600 baud; inverters
/// answer within half a second.
const ANSWER: Duration = Duration::from_secs(1);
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

    /// `count` holding registers from `start`.
    pub fn holding(&mut self, start: u16, count: u16) -> Result<Vec<u16>, String> {
        let request = modbus::read_holding(UNIT, start, count);
        self.exchange(&request, ANSWER, |reply| {
            modbus::registers(UNIT, count, reply).map_err(|e| e.to_string())
        })
    }

    /// Sends `request` and reads until `answer` makes something of what
    /// came (`Ok(None)`: more is due), within `within`.
    fn exchange<T>(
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
