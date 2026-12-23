//! The admin's logins. A browser keeps its token in a cookie; the server
//! keeps only the token's hash and when it was last used, in the data
//! directory, so a restart or an update does not log anyone out. A login
//! unused for [`IDLE_LIMIT_S`] is over.

use std::collections::HashMap;

/// A login ends after 30 days without use.
pub const IDLE_LIMIT_S: u64 = 30 * 24 * 3600;
/// How long the browser keeps the cookie: the longest browsers allow
/// (400 days); the server ends it sooner when it is not used.
pub const COOKIE_MAX_AGE_S: u64 = 400 * 24 * 3600;
/// Use is written down at most this often, so each call is not a write.
const TOUCH_EVERY_S: u64 = 3600;

/// Token hash → when it was last used (Unix seconds).
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Sessions(HashMap<String, u64>);

/// Whether a check found the login, and whether the store changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checked {
    pub valid: bool,
    pub changed: bool,
}

impl Sessions {
    pub fn open(&mut self, token_hash: String, now: u64) {
        self.0.insert(token_hash, now);
    }

    /// Whether `token_hash` is a login still in use; it counts as used now.
    /// Logins past their limit go.
    pub fn check(&mut self, token_hash: &str, now: u64) -> Checked {
        let before = self.0.len();
        self.0
            .retain(|_, used| now.saturating_sub(*used) < IDLE_LIMIT_S);
        let mut changed = self.0.len() != before;
        let valid = match self.0.get_mut(token_hash) {
            Some(used) => {
                if now.saturating_sub(*used) >= TOUCH_EVERY_S {
                    *used = now;
                    changed = true;
                }
                true
            }
            None => false,
        };
        Checked { valid, changed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 3600;

    #[test]
    fn a_login_holds_while_it_is_used_and_ends_after_thirty_idle_days() {
        let mut sessions = Sessions::default();
        sessions.open("a".into(), 1_000);
        assert!(sessions.check("a", 1_000 + 29 * DAY).valid);
        assert!(
            sessions.check("a", 1_000 + 58 * DAY).valid,
            "used on day 29: good for 30 more"
        );
        assert!(!sessions.check("a", 1_000 + 89 * DAY).valid);
        assert!(
            !sessions.check("a", 1_000 + 58 * DAY).valid,
            "once over, it stays over"
        );
        assert!(!sessions.check("b", 1_000).valid);
    }

    #[test]
    fn use_is_written_down_at_most_hourly() {
        let mut sessions = Sessions::default();
        sessions.open("a".into(), 0);
        assert_eq!(
            sessions.check("a", 60),
            Checked {
                valid: true,
                changed: false
            }
        );
        assert_eq!(
            sessions.check("a", 3_600),
            Checked {
                valid: true,
                changed: true
            }
        );
        assert_eq!(
            sessions.check("a", 3_660),
            Checked {
                valid: true,
                changed: false
            }
        );
    }

    #[test]
    fn logins_past_their_limit_are_dropped_on_any_check() {
        let mut sessions = Sessions::default();
        sessions.open("old".into(), 0);
        sessions.open("new".into(), 40 * DAY);
        assert_eq!(
            sessions.check("new", 40 * DAY),
            Checked {
                valid: true,
                changed: true
            }
        );
        let kept: Sessions =
            serde_json::from_str(&serde_json::to_string(&sessions).unwrap()).unwrap();
        assert_eq!(kept, sessions);
        assert_eq!(
            serde_json::to_value(&sessions).unwrap(),
            serde_json::json!({ "new": 40 * DAY })
        );
    }

    #[test]
    fn a_login_ends_on_the_second_its_idle_limit_is_reached() {
        let mut sessions = Sessions::default();
        sessions.open("a".into(), 0);
        assert!(sessions.check("a", IDLE_LIMIT_S - 1).valid);
        sessions.open("b".into(), 0);
        assert!(!sessions.check("b", IDLE_LIMIT_S).valid);
    }
}
