//! Start-up one step at a time (see `power_core::startup`): each task
//! waits for its turn, and says when its step is done. Each step has one
//! writer: Wi-Fi — the network thread (through `Status::set_link`), the BMS
//! — the bms thread, the server — the remote thread.

use std::sync::{Mutex, PoisonError};
#[cfg(bms)]
use std::time::Duration;

use power_core::startup::{Done, Plan, Step};

use crate::status::now_ms;

/// How often a task waiting for its turn looks again.
#[cfg(bms)]
const LOOK_EVERY: Duration = Duration::from_millis(250);

pub struct Startup {
    state: Mutex<(Plan, Done)>,
}

impl Default for Startup {
    fn default() -> Self {
        // Every step until main says which ones this device has.
        let plan = Plan {
            bms: true,
            server: true,
        };
        Self {
            state: Mutex::new((plan, Done::default())),
        }
    }
}

impl Startup {
    pub fn set_plan(&self, plan: Plan) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = plan;
    }

    /// The step is done now; the first time counts.
    pub fn done(&self, step: Step) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = match step {
            Step::Wifi => &mut state.1.wifi,
            Step::Bms => &mut state.1.bms,
            Step::Server => &mut state.1.server,
            Step::Telegram => return,
        };
        if slot.is_none() {
            *slot = Some(now_ms());
            log::info!("startup: {step:?} done");
        }
    }

    /// The step whose turn it is: for what waits its turn (Telegram, the
    /// support server, a BMS driver).
    #[cfg(any(feature = "telegram", feature = "remote", bms))]
    pub fn turn(&self) -> Step {
        let (plan, done) = *self.state.lock().unwrap_or_else(PoisonError::into_inner);
        power_core::startup::turn(plan, done, now_ms())
    }

    /// Whether `step` may go on: every step before it is over.
    #[cfg(any(feature = "remote", bms))]
    pub fn may(&self, step: Step) -> bool {
        self.turn() >= step
    }

    /// Blocks until `step` may go on: for a BMS driver's own thread.
    #[cfg(bms)]
    pub fn wait_for(&self, step: Step) {
        while !self.may(step) {
            std::thread::sleep(LOOK_EVERY);
        }
    }
}
