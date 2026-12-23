//! The last resort of a device nobody can reach in person: when one of its
//! duties (Wi-Fi, the notifier, the sensor) stops coming round, or it has
//! been off its saved Wi-Fi for a day, it restarts. A start clears what a
//! crash, a hang or a confused radio left behind.

use std::fmt;

/// A duty silent this long is stuck: its slowest round (a join, a scan, a
/// visit to a battery) takes a minute or two.
pub const STALL_AFTER_MS: u64 = 10 * 60 * 1000;

/// Off the saved Wi-Fi this long: a router off for days restarts the device
/// once a day, which costs nothing; a radio that cannot get back on does
/// not stay off for good.
pub const OFFLINE_AFTER_MS: u64 = 24 * 60 * 60 * 1000;

/// Why the device restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// This duty has not come round for `STALL_AFTER_MS`.
    Stalled(&'static str),
    /// Off the saved Wi-Fi for `OFFLINE_AFTER_MS`.
    Offline,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Verdict::Stalled(duty) => write!(f, "watchdog: {duty} stalled"),
            Verdict::Offline => f.write_str("watchdog: a day off Wi-Fi"),
        }
    }
}

/// What the device's state calls for at `now_ms`: `beats`, each duty with
/// when it last came round; `last_linked_ms`, when it was last on Wi-Fi
/// (the start, if never); `wifi_saved`, whether it has a network to be on.
pub fn verdict(
    now_ms: u64,
    beats: &[(&'static str, u64)],
    wifi_saved: bool,
    last_linked_ms: u64,
) -> Option<Verdict> {
    let silent = |since: u64| now_ms.saturating_sub(since);
    if let Some((duty, _)) = beats.iter().find(|(_, at)| silent(*at) >= STALL_AFTER_MS) {
        return Some(Verdict::Stalled(duty));
    }
    (wifi_saved && silent(last_linked_ms) >= OFFLINE_AFTER_MS).then_some(Verdict::Offline)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;
    const HOUR: u64 = 60 * MIN;

    #[test]
    fn duties_that_come_round_and_wifi_call_for_nothing() {
        let beats = [("network", 5 * HOUR), ("sensor", 5 * HOUR - MIN)];
        assert_eq!(verdict(5 * HOUR, &beats, true, 5 * HOUR), None);
    }

    #[test]
    fn a_duty_silent_for_ten_minutes_is_stalled() {
        let beats = [("network", HOUR), ("notifier", HOUR - 10 * MIN)];
        assert_eq!(
            verdict(HOUR, &beats, true, HOUR),
            Some(Verdict::Stalled("notifier"))
        );
        let beats = [("notifier", HOUR - 10 * MIN + 1)];
        assert_eq!(verdict(HOUR, &beats, true, HOUR), None, "a moment short");
    }

    #[test]
    fn a_day_off_the_saved_wifi_restarts_and_no_saved_wifi_never_does() {
        assert_eq!(verdict(24 * HOUR, &[], true, 0), Some(Verdict::Offline));
        assert_eq!(verdict(24 * HOUR - 1, &[], true, 0), None);
        assert_eq!(verdict(48 * HOUR, &[], false, 0), None, "waits for setup");
    }

    #[test]
    fn the_reason_names_the_duty() {
        assert_eq!(
            Verdict::Stalled("network").to_string(),
            "watchdog: network stalled"
        );
        assert_eq!(Verdict::Offline.to_string(), "watchdog: a day off Wi-Fi");
    }
}
