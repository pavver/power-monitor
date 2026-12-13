//! The order of start-up: Wi-Fi first, then the BMS over Bluetooth, then
//! the support server, and only then Telegram. One at a time, so that two
//! TLS handshakes and a Bluetooth connection never take the heap together,
//! and the first message already has the battery's values.
//!
//! Each step ends when it is done, or when it is not needed, or when it
//! has had its time: a step that never comes (no Wi-Fi, a BMS that is
//! busy, a server that is down) holds the ones after it for a while, never
//! for good.

/// The steps, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// Joining the saved Wi-Fi network.
    Wifi,
    /// The first reading from the BMS.
    Bms,
    /// The first check-in with the support server.
    Server,
    /// Telegram and the automations; start-up is over.
    Telegram,
}

/// The longest each step holds the ones after it, counted from when its
/// turn came.
pub const WIFI_WAIT_MS: u64 = 30_000;
pub const BMS_WAIT_MS: u64 = 30_000;
/// The check-in's own timeout is 40 s.
pub const SERVER_WAIT_MS: u64 = 45_000;

/// Which steps this device has: no BMS chosen, or remote support off, and
/// that step is passed at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub bms: bool,
    pub server: bool,
}

/// When each step was done, in ms since boot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Done {
    /// Wi-Fi joined, or known not to come (no network saved).
    pub wifi: Option<u64>,
    pub bms: Option<u64>,
    pub server: Option<u64>,
}

/// The step whose turn it is at `now_ms`: every step before it is over.
pub fn turn(plan: Plan, done: Done, now_ms: u64) -> Step {
    let steps = [
        (Step::Wifi, true, done.wifi, WIFI_WAIT_MS),
        (Step::Bms, plan.bms, done.bms, BMS_WAIT_MS),
        (Step::Server, plan.server, done.server, SERVER_WAIT_MS),
    ];
    // Each step's turn starts when the one before it ended.
    let mut from = 0;
    for (step, needed, at, wait) in steps {
        let end = match (needed, at) {
            (false, _) => from,
            (true, None) => from + wait,
            (true, Some(at)) => at.clamp(from, from + wait),
        };
        if now_ms < end {
            return step;
        }
        from = end;
    }
    Step::Telegram
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Plan = Plan {
        bms: true,
        server: true,
    };

    #[test]
    fn each_step_waits_for_the_one_before() {
        let mut done = Done::default();
        assert_eq!(turn(ALL, done, 0), Step::Wifi);
        done.wifi = Some(4_000);
        assert_eq!(turn(ALL, done, 4_000), Step::Bms);
        done.bms = Some(9_000);
        assert_eq!(turn(ALL, done, 9_000), Step::Server);
        done.server = Some(11_000);
        assert_eq!(turn(ALL, done, 11_000), Step::Telegram);
    }

    #[test]
    fn a_step_the_device_does_not_have_is_passed_at_once() {
        let done = Done {
            wifi: Some(4_000),
            ..Done::default()
        };
        let no_bms = Plan {
            bms: false,
            server: true,
        };
        assert_eq!(turn(no_bms, done, 4_000), Step::Server);
        let neither = Plan {
            bms: false,
            server: false,
        };
        assert_eq!(turn(neither, done, 4_000), Step::Telegram);
    }

    #[test]
    fn a_step_that_does_not_come_holds_the_rest_only_for_its_time() {
        // No Wi-Fi: its time counts from boot.
        let mut done = Done::default();
        assert_eq!(turn(ALL, done, WIFI_WAIT_MS - 1), Step::Wifi);
        assert_eq!(turn(ALL, done, WIFI_WAIT_MS), Step::Bms);
        // A busy BMS: its time counts from when its turn came.
        done.wifi = Some(5_000);
        assert_eq!(turn(ALL, done, 5_000 + BMS_WAIT_MS - 1), Step::Bms);
        assert_eq!(turn(ALL, done, 5_000 + BMS_WAIT_MS), Step::Server);
        // A server that does not answer.
        let server_from = 5_000 + BMS_WAIT_MS;
        assert_eq!(
            turn(ALL, done, server_from + SERVER_WAIT_MS - 1),
            Step::Server
        );
        assert_eq!(
            turn(ALL, done, server_from + SERVER_WAIT_MS),
            Step::Telegram
        );
    }

    #[test]
    fn a_step_done_early_is_over_when_its_turn_comes() {
        // The BMS answered before Wi-Fi was up: no wait once Wi-Fi is.
        let done = Done {
            wifi: Some(8_000),
            bms: Some(6_000),
            server: None,
        };
        assert_eq!(turn(ALL, done, 8_000), Step::Server);
    }

    #[test]
    fn the_turn_only_goes_forward() {
        let done = Done {
            wifi: Some(3_000),
            bms: None,
            server: Some(1_000),
        };
        let turns: Vec<Step> = (0..80).map(|s| turn(ALL, done, s * 1_000)).collect();
        assert!(turns.windows(2).all(|pair| pair[0] <= pair[1]), "{turns:?}");
        assert_eq!(turns[2], Step::Wifi);
        assert_eq!(turns[3], Step::Bms);
        assert_eq!(turns[3 + 30], Step::Telegram);
    }
}
