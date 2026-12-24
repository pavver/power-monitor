//! A Wi-Fi change made over remote support is on trial: the device can be
//! reached only through the support server, so a network that does not
//! lead back to it would strand the device for good. The new network is
//! kept only once the server is reached through it; otherwise the device
//! goes back to the one it had.

/// How long the new network has to reach the server. In a session the
/// device calls it every few seconds.
pub const TRIAL_MS: u64 = 5 * 60 * 1000;

/// What a Wi-Fi change on trial calls for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialStep {
    /// Not decided yet.
    Wait,
    /// The server answered through the new network: save it.
    Keep,
    /// `TRIAL_MS` passed without that: back to the network before.
    GoBack,
}

/// The step for a change made at `started_ms`, at `now_ms`, the server
/// last reached at `last_contact_ms`.
pub fn trial_step(started_ms: u64, now_ms: u64, last_contact_ms: Option<u64>) -> TrialStep {
    if last_contact_ms.is_some_and(|at| at >= started_ms) {
        TrialStep::Keep
    } else if now_ms.saturating_sub(started_ms) >= TRIAL_MS {
        TrialStep::GoBack
    } else {
        TrialStep::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;

    #[test]
    fn the_server_reached_through_the_new_network_keeps_it() {
        assert_eq!(
            trial_step(10 * MIN, 11 * MIN, Some(10 * MIN + 1)),
            TrialStep::Keep
        );
        assert_eq!(
            trial_step(10 * MIN, 30 * MIN, Some(10 * MIN)),
            TrialStep::Keep
        );
    }

    #[test]
    fn five_minutes_without_the_server_go_back() {
        let before = Some(9 * MIN);
        assert_eq!(
            trial_step(10 * MIN, 14 * MIN, before),
            TrialStep::Wait,
            "contact from before"
        );
        assert_eq!(trial_step(10 * MIN, 15 * MIN - 1, None), TrialStep::Wait);
        assert_eq!(trial_step(10 * MIN, 15 * MIN, before), TrialStep::GoBack);
        assert_eq!(trial_step(10 * MIN, 15 * MIN, None), TrialStep::GoBack);
    }
}
