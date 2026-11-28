//! Samples both optocouplers once per millisecond and feeds a detector for
//! each: the mains right after the meter, and the second input wherever the
//! user wired it, watched only while it is switched on.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::gpio::{Input, InputPin, PinDriver, Pull};
use power_core::message::Notice;
use power_core::power::{Change, Line, PowerState, Switchable};

use crate::settings::Settings;
use crate::status::{now_ms, Status};

/// Samples per window, one per FreeRTOS tick (1 ms, see sdkconfig.defaults).
const WINDOW_SAMPLES: u32 = 100;
/// Ten 100 ms windows: a state must hold for a second to count.
const CONFIRM_WINDOWS: u32 = 10;

/// The state each line had before a planned restart.
#[derive(Debug, Clone, Copy, Default)]
pub struct Kept {
    pub mains: Option<PowerState>,
    pub mains2: Option<PowerState>,
}

impl Kept {
    pub fn get(&self, line: Line) -> Option<PowerState> {
        match line {
            Line::Mains => self.mains,
            Line::Mains2 => self.mains2,
        }
    }
}

/// One line: its pin and what has been seen on it.
struct Watched {
    line: Line,
    input: PinDriver<'static, Input>,
    detector: Switchable,
}

pub fn spawn(
    pins: (impl InputPin + 'static, impl InputPin + 'static),
    notices: Sender<Notice>,
    status: Arc<Status>,
    settings: Arc<Settings>,
    kept: Kept,
) -> anyhow::Result<()> {
    let watch = |line, input| {
        let enabled = enabled(&settings, line);
        // After a planned restart only a change is news; the start-up is not.
        let kept = kept.get(line).filter(|_| enabled);
        if let Some(state) = kept {
            status.set_power(line, Some((state, None)));
        }
        Watched { line, input, detector: Switchable::new(CONFIRM_WINDOWS, kept, enabled) }
    };
    let mut watched = [
        watch(Line::Mains, PinDriver::input(pins.0, Pull::Up)?),
        watch(Line::Mains2, PinDriver::input(pins.1, Pull::Up)?),
    ];
    crate::tasks::spawn("sensor", 3 * 1024, move || loop {
        let started_ms = now_ms();
        let windows = window(&watched);
        for (watched, window) in watched.iter_mut().zip(windows) {
            let change = watched.detector.observe(enabled(&settings, watched.line), window, started_ms);
            if let Some(change) = change {
                tell(watched.line, change, &status, &notices);
            }
        }
    })?;
    Ok(())
}

fn enabled(settings: &Settings, line: Line) -> bool {
    match line {
        Line::Mains => true,
        Line::Mains2 => settings.mains2_enabled(),
    }
}

fn tell(line: Line, change: Change, status: &Status, notices: &Sender<Notice>) {
    log::info!("{} {change:?}", line.name());
    let state = match change {
        Change::Confirmed(event) => {
            status.set_power(line, Some((event.state, event.began_ms())));
            Some(event.state)
        }
        Change::Off => {
            status.set_power(line, None);
            None
        }
    };
    // Nobody listens until the bot is configured; that is fine.
    let _ = notices.send(Notice::Power { line, state });
}

#[cfg(not(mock_mains))]
fn window(watched: &[Watched; 2]) -> [PowerState; 2] {
    count_low_samples(watched).map(power_core::power::classify_window)
}

/// What a mock build's page set, held for one window's time.
#[cfg(mock_mains)]
fn window(_watched: &[Watched; 2]) -> [PowerState; 2] {
    FreeRtos::delay_ms(WINDOW_SAMPLES);
    mock::PRESENT.each_ref().map(|present| {
        if present.load(std::sync::atomic::Ordering::Relaxed) {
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
fn count_low_samples(watched: &[Watched; 2]) -> [u32; 2] {
    let mut low = [0; 2];
    for _ in 0..WINDOW_SAMPLES {
        for (count, watched) in low.iter_mut().zip(watched) {
            *count += u32::from(watched.input.is_low());
        }
        FreeRtos::delay_ms(1);
    }
    low
}
