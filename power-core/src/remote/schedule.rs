//! When remote support calls the server: the check-in schedule, the session's
//! phases, and the restart after a long silence.

use super::{
    CheckIn, RemoteError, CHECKIN_EVERY_MS, FIRST_CHECKIN_MS, SESSION_IDLE_MS, SOON_CHECKIN_MS,
};

/// Where remote support stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    /// The next check-in is due at this monotonic time.
    Waiting {
        at_ms: u64,
    },
    /// Open; the last request (or the opening) was at this time.
    Session {
        last_ms: u64,
    },
}

/// What the remote thread should do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Nothing until woken.
    Never,
    Sleep {
        ms: u64,
    },
    CheckIn,
    Poll,
}

/// When to call the server. Monotonic milliseconds in, decisions out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    phase: Phase,
    /// Started and the server has not answered a check-in since.
    starting: bool,
}

impl Schedule {
    pub fn new(enabled: bool, now_ms: u64) -> Self {
        let mut schedule = Self {
            phase: Phase::Off,
            starting: false,
        };
        schedule.set_enabled(enabled, now_ms);
        schedule
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether the next check-in tells the server the device has started.
    pub fn starting(&self) -> bool {
        self.starting
    }

    pub fn set_enabled(&mut self, enabled: bool, now_ms: u64) {
        if enabled && self.phase == Phase::Off {
            self.starting = true;
        }
        self.phase = match (enabled, self.phase) {
            (false, _) => Phase::Off,
            (true, Phase::Off) => Phase::Waiting {
                at_ms: now_ms + FIRST_CHECKIN_MS,
            },
            (true, running) => running,
        };
    }

    /// After a check-in. A failed one waits the hour, or two minutes while
    /// the start is not yet heard.
    pub fn checked_in(&mut self, answer: Result<CheckIn, RemoteError>, now_ms: u64) {
        if self.phase == Phase::Off {
            return;
        }
        let failed_after = if self.starting {
            SOON_CHECKIN_MS
        } else {
            CHECKIN_EVERY_MS
        };
        self.starting &= answer.is_err();
        self.phase = match answer {
            Ok(CheckIn::Session) => Phase::Session { last_ms: now_ms },
            Ok(CheckIn::Soon) => Phase::Waiting {
                at_ms: now_ms + SOON_CHECKIN_MS,
            },
            Ok(CheckIn::Idle) => Phase::Waiting {
                at_ms: now_ms + CHECKIN_EVERY_MS,
            },
            Err(_) => Phase::Waiting {
                at_ms: now_ms + failed_after,
            },
        };
    }

    /// "Connect now" on the panel: a session without waiting for the hour.
    pub fn connect_now(&mut self, now_ms: u64) {
        if self.phase != Phase::Off {
            self.phase = Phase::Session { last_ms: now_ms };
        }
    }

    /// Another server: whatever session there was is with the one before,
    /// so the new one is checked in with soon.
    pub fn check_in_again(&mut self, now_ms: u64) {
        if self.phase != Phase::Off {
            self.phase = Phase::Waiting {
                at_ms: now_ms + FIRST_CHECKIN_MS,
            };
        }
    }

    /// A request went through the session.
    pub fn used(&mut self, now_ms: u64) {
        if let Phase::Session { last_ms } = &mut self.phase {
            *last_ms = now_ms;
        }
    }

    /// The session closed (by the server, the panel, or a failure). The
    /// next check-in comes soon: the owner may have marked the device as
    /// waited for meanwhile, and only a check-in tells it so.
    pub fn end(&mut self, now_ms: u64) {
        if self.phase != Phase::Off {
            self.phase = Phase::Waiting {
                at_ms: now_ms + SOON_CHECKIN_MS,
            };
        }
    }

    /// What is due at `now_ms`; an idle session closes here.
    pub fn due(&mut self, now_ms: u64) -> Due {
        if let Phase::Session { last_ms } = self.phase {
            if now_ms >= last_ms + SESSION_IDLE_MS {
                self.end(now_ms);
            }
        }
        match self.phase {
            Phase::Off => Due::Never,
            Phase::Session { .. } => Due::Poll,
            Phase::Waiting { at_ms } if now_ms >= at_ms => Due::CheckIn,
            Phase::Waiting { at_ms } => Due::Sleep { ms: at_ms - now_ms },
        }
    }
}

/// A day without the server while on Wi-Fi: the remote thread is stuck or
/// gone, and a device nobody can reach in person restarts to get it back.
pub const RESTART_AFTER_SILENCE_MS: u64 = 24 * CHECKIN_EVERY_MS;

/// What the last-resort restart looks at, from outside the remote thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    /// Remote support is on, with a server to call.
    pub server_on: bool,
    /// On the home network now.
    pub linked: bool,
    /// When the server last answered; never: counted from the start.
    pub last_contact_ms: Option<u64>,
}

impl Silence {
    pub fn restart_due(&self, now_ms: u64) -> bool {
        let silent_ms = now_ms.saturating_sub(self.last_contact_ms.unwrap_or(0));
        self.server_on && self.linked && silent_ms >= RESTART_AFTER_SILENCE_MS
    }
}
