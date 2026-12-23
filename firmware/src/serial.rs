//! A serial line (the `uart` base): a UART joined to one chip of the board
//! (power_core::serial) at one speed, 8N1. One owner asks and waits for
//! the answer. Through an RS485 transceiver the UART drives its DE pin
//! (half duplex); through RS232 or TTL there is none. A line that closes
//! lets its pins go, so another chip can take the UART.

use std::time::{Duration, Instant};

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::{AnyInputPin, AnyOutputPin};
use esp_idf_svc::hal::uart::{config, Uart, UartDriver};
use esp_idf_svc::hal::units::Hertz;
use esp_idf_svc::sys;

#[cfg(inverter)]
use power_core::modbus;
use power_core::serial::Chip;

/// A block of 40 registers takes about 0.1 s at 9600 baud; inverters
/// answer within half a second.
#[cfg(inverter)]
const ANSWER: Duration = Duration::from_secs(1);
/// The longest silence inside an answer before it is given up on.
const READ_WAIT: Duration = Duration::from_millis(100);

pub struct Line<'d> {
    uart: UartDriver<'d>,
    chip: Chip,
    /// Who answers, for the errors: "інвертор", "BMS".
    peer: &'static str,
}

impl<'d> Line<'d> {
    /// Joins `uart` to `chip`. Its pins are the serial lines' alone:
    /// build.rs stops a build that gives one to anything else.
    pub fn open<U: Uart + 'd>(
        uart: U,
        chip: Chip,
        baud: u32,
        peer: &'static str,
    ) -> anyhow::Result<Self> {
        let mode = match chip.de {
            Some(_) => config::Mode::RS485HalfDuplex,
            None => config::Mode::UART,
        };
        let config = config::Config::new().baudrate(Hertz(baud)).mode(mode);
        // SAFETY: the pins are taken by nothing else (see above), and
        // each line, the only user of its chips, opens one at a time.
        let (tx, rx, de) = unsafe {
            (
                AnyOutputPin::steal(chip.tx),
                AnyInputPin::steal(chip.rx),
                chip.de.map(|pin| AnyOutputPin::steal(pin)),
            )
        };
        let uart = UartDriver::new(uart, tx, rx, Option::<AnyInputPin>::None, de, &config)?;
        Ok(Self { uart, chip, peer })
    }

    /// `count` holding registers from `start` of the device at `unit`.
    #[cfg(inverter)]
    pub fn holding(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<u16>, String> {
        let request = modbus::read_holding(unit, start, count);
        self.exchange(&request, ANSWER, |reply| {
            modbus::registers(unit, count, reply).map_err(|e| e.to_string())
        })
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
        if let Err(error) = self.uart.clear_rx() {
            log::warn!("serial: clearing input: {error}");
        }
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
                    format!("{} не відповідає (перевірте дроти й адресу)", self.peer)
                } else {
                    format!("відповідь обірвалась ({})", self.peer)
                });
            }
            let wait = TickType::from(READ_WAIT).ticks();
            // The driver says a silent wait as a timeout, not as no bytes.
            let read = match self.uart.read(&mut chunk, wait) {
                Ok(read) => read,
                Err(e) if e.code() == sys::ESP_ERR_TIMEOUT => 0,
                Err(e) => return Err(e.to_string()),
            };
            received.extend_from_slice(&chunk[..read]);
        }
    }
}

impl Drop for Line<'_> {
    /// The GPIO matrix keeps a pin on the UART after the driver goes: the
    /// pins go back to inputs, TX idle high and DE held low, so the chip
    /// left neither sends nor holds an RS485 bus.
    fn drop(&mut self) {
        // SAFETY: plain register writes on the line's own pins.
        unsafe {
            sys::gpio_reset_pin(self.chip.tx.into());
            if let Some(de) = self.chip.de {
                sys::gpio_reset_pin(de.into());
                sys::gpio_set_pull_mode(de.into(), sys::gpio_pull_mode_t_GPIO_PULLDOWN_ONLY);
            }
        }
    }
}
