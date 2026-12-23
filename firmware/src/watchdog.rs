//! The device's own watchdog (power_core::liveness): the network, the
//! sensor and the notifier mark each round they make; a timer looks every
//! minute and restarts the device when one has stopped coming round, when
//! it has been off its saved Wi-Fi for a day, or when its memory has had no
//! room for a TLS connection for half an hour.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use esp_idf_svc::timer::EspTaskTimerService;
use power_core::api::Link;
use power_core::liveness::{self, Health, Verdict, ROOMY_BLOCK_BYTES};

use crate::settings::Settings;
use crate::status::{now_ms, Status};

/// A thread whose rounds the watchdog counts on.
#[derive(Debug, Clone, Copy)]
pub enum Duty {
    Network,
    Sensor,
    #[cfg(notifier)]
    Notifier,
}

const DUTIES: &[Duty] = &[
    Duty::Network,
    Duty::Sensor,
    #[cfg(notifier)]
    Duty::Notifier,
];

impl Duty {
    fn name(self) -> &'static str {
        match self {
            Duty::Network => "network",
            Duty::Sensor => "sensor",
            #[cfg(notifier)]
            Duty::Notifier => "notifier",
        }
    }
}

/// Each duty's last round, in seconds since boot (no 64-bit atomics here).
static ROUNDS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

const LOOK_EVERY: Duration = Duration::from_secs(60);

fn now_s() -> u32 {
    u32::try_from(now_ms() / 1000).unwrap_or(u32::MAX)
}

/// `duty` made a round.
pub fn beat(duty: Duty) {
    ROUNDS[duty as usize].store(now_s(), Ordering::Relaxed);
}

/// Starts looking; from here on each duty must come round.
pub fn start(settings: Arc<Settings>, status: Arc<Status>) -> anyhow::Result<()> {
    for &duty in DUTIES {
        beat(duty);
    }
    let mut last_linked_ms = now_ms();
    let mut last_roomy_ms = now_ms();
    let mut restarting = false;
    let timer = EspTaskTimerService::new()?.timer(move || {
        let now = now_ms();
        if matches!(status.link(), Link::Connected { .. }) {
            last_linked_ms = now;
        }
        if largest_free_block() >= ROOMY_BLOCK_BYTES {
            last_roomy_ms = now;
        }
        let rounds: Vec<(&'static str, u64)> = DUTIES
            .iter()
            .map(|&d| {
                (
                    d.name(),
                    u64::from(ROUNDS[d as usize].load(Ordering::Relaxed)) * 1000,
                )
            })
            .collect();
        let health = Health {
            now_ms: now,
            beats: &rounds,
            wifi_saved: settings.wifi().is_some(),
            last_linked_ms,
            last_roomy_ms,
        };
        let Some(verdict) = liveness::verdict(&health) else {
            return;
        };
        if std::mem::replace(&mut restarting, true) {
            return;
        }
        log::error!("{verdict}: restarting");
        let (settings, status) = (settings.clone(), status.clone());
        // The timer task's stack is small: the restart writes settings.
        let spawned = crate::tasks::spawn("restart", 4 * 1024, move || match verdict {
            // A stuck duty is a fault: the crash record keeps which.
            Verdict::Stalled(_) => crate::tasks::abort_with(&verdict.to_string()),
            // The others are not: a planned restart keeps the power state.
            Verdict::Offline | Verdict::Cramped => crate::web::planned_restart(&settings, &status),
        });
        if let Err(error) = spawned {
            // Short of memory, likely why a duty stalled: restart here.
            crate::tasks::abort_with(&format!("{verdict}; restart thread: {error}"));
        }
    })?;
    timer.every(LOOK_EVERY)?;
    // Looks for as long as the device runs.
    std::mem::forget(timer);
    Ok(())
}

/// The largest block the heap can hand out now.
fn largest_free_block() -> usize {
    // SAFETY: a plain query of the heap.
    unsafe { esp_idf_svc::sys::heap_caps_get_largest_free_block(esp_idf_svc::sys::MALLOC_CAP_8BIT) }
}
