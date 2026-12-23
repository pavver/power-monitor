//! Samples both optocouplers once per millisecond and hands each window to
//! `Lines`: the mains right after the meter, and the second input wherever
//! the user wired it, watched only where it is wired (`Settings::mains2`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::gpio::{Input, InputPin, PinDriver, Pull};
use power_core::message::Notice;
use power_core::power::{Kept, Line, Lines, PowerEvent, PowerState};

use crate::status::{now_ms, Status};

/// Samples per window, one per FreeRTOS tick (1 ms, see sdkconfig.defaults).
const WINDOW_SAMPLES: u32 = 100;
/// Ten 100 ms windows: a state must hold for a second to count.
const CONFIRM_WINDOWS: u32 = 10;

/// The pins, mains first.
type Inputs = [PinDriver<'static, Input>; 2];

pub fn spawn(
    pins: (impl InputPin + 'static, impl InputPin + 'static),
    notices: Sender<Notice>,
    status: Arc<Status>,
    kept: Kept,
    mains2: bool,
) -> anyhow::Result<()> {
    // Every board pulls each optocoupler up with its own 100 kΩ (R8, R13):
    // one inside would only add current while the mains is on, and
    // GPIO34–39 have none.
    let inputs: Inputs = [
        PinDriver::input(pins.0, Pull::Floating)?,
        PinDriver::input(pins.1, Pull::Floating)?,
    ];
    // After a planned restart only a change is news; the start-up is not.
    for (line, state) in [(Line::Mains, kept.mains), (Line::Mains2, kept.mains2)] {
        if let Some(state) = state {
            status.set_power(line, Some((state, None)));
        }
    }
    let mut lines = Lines::new(CONFIRM_WINDOWS, kept, mains2);
    crate::tasks::spawn("sensor", 3 * 1024, move || loop {
        crate::watchdog::beat(crate::watchdog::Duty::Sensor);
        let started_ms = now_ms();
        let windows = window(&inputs);
        for (line, event) in lines.observe(windows, started_ms) {
            tell(line, event, &status, &notices);
        }
        status.set_input2(lines.input2());
    })?;
    Ok(())
}

fn tell(line: Line, event: PowerEvent, status: &Status, notices: &Sender<Notice>) {
    log::info!("{} {event:?}", line.name());
    status.set_power(line, Some((event.state, event.began_ms())));
    status.set_lasted(line, event.lasted_ms());
    // Nobody listens until the bot is configured; that is fine.
    if let Err(error) = notices.send(Notice::Power {
        line,
        state: event.state,
        lasted_ms: event.lasted_ms(),
    }) {
        log::debug!("power notice: nobody listens: {error}");
    }
}

/// The low samples each pin had in the last window, of `WINDOW_SAMPLES`:
/// what "Ресурси" shows to tell a line held low from a noisy one.
pub static LAST_LOW: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

pub const SAMPLES_PER_WINDOW: u32 = WINDOW_SAMPLES;

#[cfg(not(mock_mains))]
fn window(inputs: &Inputs) -> [PowerState; 2] {
    let low = count_low_samples(inputs);
    for (last, count) in LAST_LOW.iter().zip(low) {
        last.store(count, Ordering::Relaxed);
    }
    low.map(power_core::power::classify_window)
}

/// What a mock build's page set, held for one window's time.
#[cfg(mock_mains)]
fn window(_inputs: &Inputs) -> [PowerState; 2] {
    FreeRtos::delay_ms(WINDOW_SAMPLES);
    mock::PRESENT.each_ref().map(|present| {
        if present.load(Ordering::Relaxed) {
            PowerState::Present
        } else {
            PowerState::Absent
        }
    })
}

#[cfg(mock_mains)]
pub mod mock {
    use std::sync::atomic::AtomicBool;

    /// The state of each line a mock build pretends to see: mains, mains2.
    pub static PRESENT: [AtomicBool; 2] = [AtomicBool::new(true), AtomicBool::new(true)];
}

/// Low samples of each pin in one window, both read in the same millisecond.
#[cfg_attr(mock_mains, allow(dead_code))]
fn count_low_samples(inputs: &Inputs) -> [u32; 2] {
    let mut low = [0; 2];
    for _ in 0..WINDOW_SAMPLES {
        for (count, input) in low.iter_mut().zip(inputs) {
            *count += u32::from(input.is_low());
        }
        FreeRtos::delay_ms(1);
    }
    low
}
