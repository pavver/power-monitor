//! The last resort of a device nobody can reach in person: when one of its
//! duties (Wi-Fi, the notifier, the sensor) stops coming round, it has been
//! off its saved Wi-Fi for a day, or its memory has stayed too broken up for
//! a TLS connection, it restarts. A start clears what a hang, a leak or a
//! confused radio left behind.

use std::fmt;

/// A duty silent this long is stuck: its slowest round (a join, a scan, a
/// visit to a battery) takes a minute or two.
pub const STALL_AFTER_MS: u64 = 10 * 60 * 1000;

/// Off the saved Wi-Fi this long: a router off for days restarts the device
/// once a day, which costs nothing; a radio that cannot get back on does
/// not stay off for good.
pub const OFFLINE_AFTER_MS: u64 = 24 * 60 * 60 * 1000;

/// A free block smaller than this cannot hold a TLS connection's buffers:
/// Telegram, MQTT over TLS and remote support all stop.
pub const ROOMY_BLOCK_BYTES: usize = 12 * 1024;

/// Short of such a block this long: not a passing peak but a leak, or a
/// heap broken up for good.
pub const CRAMPED_AFTER_MS: u64 = 30 * 60 * 1000;

/// What the device looks like to its watchdog, at `now_ms`.
pub struct Health<'a> {
    pub now_ms: u64,
    /// Each duty with when it last came round.
    pub beats: &'a [(&'static str, u64)],
    /// Whether there is a saved network to be on.
    pub wifi_saved: bool,
    /// When it was last on Wi-Fi (the start, if never).
    pub last_linked_ms: u64,
    /// When its largest free block last held `ROOMY_BLOCK_BYTES`.
    pub last_roomy_ms: u64,
}

/// Why the device restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// This duty has not come round for `STALL_AFTER_MS`.
    Stalled(&'static str),
    /// Off the saved Wi-Fi for `OFFLINE_AFTER_MS`.
    Offline,
    /// No room for a TLS connection for `CRAMPED_AFTER_MS`.
    Cramped,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Verdict::Stalled(duty) => write!(f, "watchdog: {duty} stalled"),
            Verdict::Offline => f.write_str("watchdog: a day off Wi-Fi"),
            Verdict::Cramped => f.write_str("watchdog: memory too broken up for TLS"),
        }
    }
}

/// What the device's `health` calls for: a stall first, then a day off
/// Wi-Fi, then cramped memory.
pub fn verdict(health: &Health) -> Option<Verdict> {
    let since = |at: u64| health.now_ms.saturating_sub(at);
    if let Some((duty, _)) = health
        .beats
        .iter()
        .find(|(_, at)| since(*at) >= STALL_AFTER_MS)
    {
        return Some(Verdict::Stalled(duty));
    }
    if health.wifi_saved && since(health.last_linked_ms) >= OFFLINE_AFTER_MS {
        return Some(Verdict::Offline);
    }
    (since(health.last_roomy_ms) >= CRAMPED_AFTER_MS).then_some(Verdict::Cramped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;
    const HOUR: u64 = 60 * MIN;

    /// Everything well at `now`: no duty, on Wi-Fi and roomy just now.
    fn well(now_ms: u64) -> Health<'static> {
        Health {
            now_ms,
            beats: &[],
            wifi_saved: true,
            last_linked_ms: now_ms,
            last_roomy_ms: now_ms,
        }
    }

    #[test]
    fn duties_that_come_round_and_wifi_call_for_nothing() {
        let beats = [("network", 5 * HOUR), ("sensor", 5 * HOUR - MIN)];
        assert_eq!(
            verdict(&Health {
                beats: &beats,
                ..well(5 * HOUR)
            }),
            None
        );
    }

    #[test]
    fn a_duty_silent_for_ten_minutes_is_stalled() {
        let beats = [("network", HOUR), ("notifier", HOUR - 10 * MIN)];
        assert_eq!(
            verdict(&Health {
                beats: &beats,
                ..well(HOUR)
            }),
            Some(Verdict::Stalled("notifier"))
        );
        let beats = [("notifier", HOUR - 10 * MIN + 1)];
        let health = Health {
            beats: &beats,
            ..well(HOUR)
        };
        assert_eq!(verdict(&health), None, "a moment short");
    }

    #[test]
    fn a_day_off_the_saved_wifi_restarts_and_no_saved_wifi_never_does() {
        let off = |now_ms, wifi_saved| Health {
            wifi_saved,
            last_linked_ms: 0,
            ..well(now_ms)
        };
        assert_eq!(verdict(&off(24 * HOUR, true)), Some(Verdict::Offline));
        assert_eq!(verdict(&off(24 * HOUR - 1, true)), None);
        assert_eq!(verdict(&off(48 * HOUR, false)), None, "waits for setup");
    }

    #[test]
    fn half_an_hour_without_room_for_tls_restarts() {
        let cramped = |now_ms| Health {
            last_roomy_ms: HOUR,
            ..well(now_ms)
        };
        assert_eq!(verdict(&cramped(HOUR + 30 * MIN)), Some(Verdict::Cramped));
        assert_eq!(
            verdict(&cramped(HOUR + 30 * MIN - 1)),
            None,
            "a passing peak"
        );
    }

    #[test]
    fn room_for_tls_is_twelve_kilobytes() {
        // An in-record TLS buffer and its context: below this the next
        // handshake fails.
        assert_eq!(ROOMY_BLOCK_BYTES, 12_288);
    }

    #[test]
    fn a_stall_is_named_before_the_rest() {
        let beats = [("sensor", 0)];
        let health = Health {
            beats: &beats,
            last_linked_ms: 0,
            last_roomy_ms: 0,
            ..well(48 * HOUR)
        };
        assert_eq!(verdict(&health), Some(Verdict::Stalled("sensor")));
        let health = Health {
            beats: &[],
            ..health
        };
        assert_eq!(verdict(&health), Some(Verdict::Offline));
    }

    #[test]
    fn the_reason_names_the_duty() {
        assert_eq!(
            Verdict::Stalled("network").to_string(),
            "watchdog: network stalled"
        );
        assert_eq!(Verdict::Offline.to_string(), "watchdog: a day off Wi-Fi");
        assert_eq!(
            Verdict::Cramped.to_string(),
            "watchdog: memory too broken up for TLS"
        );
    }
}
