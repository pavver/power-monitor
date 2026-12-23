//! The login's shadow ban. After [`STRIKES`] failed logins an address is
//! banned for [`BAN_S`]; every login it tries meanwhile starts that time
//! again and is answered "wrong password", whatever the password, so a
//! guesser cannot tell it has been shut out. Failures older than `BAN_S`
//! are forgotten, and a login that gets in clears its address.

use std::collections::HashMap;

pub const STRIKES: u32 = 3;
pub const BAN_S: u64 = 5 * 60;

#[derive(Debug, Clone, Copy)]
struct Record {
    failures: u32,
    /// The last attempt (Unix seconds).
    at: u64,
}

/// Failed logins by address.
#[derive(Debug, Default)]
pub struct Bans(HashMap<String, Record>);

impl Bans {
    /// A login attempt from `address`: whether it is banned. A banned
    /// address's attempt starts its ban again.
    pub fn attempt(&mut self, address: &str, now: u64) -> bool {
        self.0
            .retain(|_, record| now.saturating_sub(record.at) < BAN_S);
        match self.0.get_mut(address) {
            Some(record) if record.failures >= STRIKES => {
                record.at = now;
                true
            }
            _ => false,
        }
    }

    pub fn failed(&mut self, address: &str, now: u64) {
        let record = self.0.entry(address.to_string()).or_insert(Record {
            failures: 0,
            at: now,
        });
        record.failures += 1;
        record.at = now;
    }

    pub fn succeeded(&mut self, address: &str) {
        self.0.remove(address);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: &str = "203.0.113.7";

    fn failing(bans: &mut Bans, times: u32, now: u64) {
        for _ in 0..times {
            assert!(!bans.attempt(IP, now));
            bans.failed(IP, now);
        }
    }

    #[test]
    fn three_failures_ban_the_address_and_no_other() {
        let mut bans = Bans::default();
        failing(&mut bans, 2, 0);
        assert!(!bans.attempt(IP, 10), "two are not enough");
        bans.failed(IP, 10);
        assert!(bans.attempt(IP, 20));
        assert!(!bans.attempt("198.51.100.1", 20));
    }

    #[test]
    fn each_attempt_while_banned_starts_the_five_minutes_again() {
        let mut bans = Bans::default();
        failing(&mut bans, 3, 0);
        assert!(bans.attempt(IP, BAN_S - 1));
        assert!(
            bans.attempt(IP, 2 * BAN_S - 2),
            "the try at 299 s moved the end"
        );
        assert!(
            !bans.attempt(IP, 3 * BAN_S - 2),
            "five quiet minutes end it"
        );
    }

    #[test]
    fn failures_are_forgotten_after_five_minutes_and_a_login_clears_them() {
        let mut bans = Bans::default();
        failing(&mut bans, 2, 0);
        failing(&mut bans, 1, BAN_S);
        assert!(
            !bans.attempt(IP, BAN_S + 1),
            "the first two were too long ago"
        );
        failing(&mut bans, 1, BAN_S + 2);
        bans.succeeded(IP);
        failing(&mut bans, 2, BAN_S + 3);
        assert!(!bans.attempt(IP, BAN_S + 4));
    }

    #[test]
    fn quiet_addresses_are_dropped() {
        let mut bans = Bans::default();
        failing(&mut bans, 3, 0);
        bans.attempt("198.51.100.1", BAN_S);
        assert!(bans.0.is_empty());
    }

    #[test]
    fn a_ban_lasts_five_minutes() {
        let mut bans = Bans::default();
        failing(&mut bans, 3, 0);
        assert!(bans.attempt(IP, 299));
        let mut later = Bans::default();
        failing(&mut later, 3, 0);
        assert!(!later.attempt(IP, 300));
    }
}
