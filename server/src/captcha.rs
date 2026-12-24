//! The login's proof of work (ALTCHA): the server hands out a signed
//! challenge, the browser spends a moment solving it, and the login sends
//! the solution. Each solution is good for one login within [`LIFETIME_S`],
//! so guessing the password costs a solved challenge per try, while a
//! person types nothing.

use std::collections::HashMap;

use altcha::{
    create_challenge, verify_solution, Challenge, CreateChallengeOptions, Payload,
    VerifySolutionOptions,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rand::{Rng, RngExt};

pub const LIFETIME_S: i64 = 300;
const ALGORITHM: &str = "PBKDF2/SHA-256";

/// How much work a challenge asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    /// PBKDF2 iterations per attempt.
    cost: u32,
    /// The answer lies in `counter.0..=counter.1` attempts.
    counter: (u32, u32),
}

impl Work {
    /// About a second on one thread of a laptop (0.6 ms an attempt, 1750
    /// on average); the widget spreads the attempts over its workers.
    pub const LOGIN: Self = Self {
        cost: 1_000,
        counter: (1_000, 2_500),
    };
    /// For tests: solved at once.
    pub const TRIVIAL: Self = Self {
        cost: 1,
        counter: (1, 20),
    };
}

/// The challenges' secrets and the solutions already used.
pub struct Gate {
    work: Work,
    secret: String,
    key_secret: String,
    /// Signature of a redeemed challenge → when it would have expired.
    used: HashMap<String, i64>,
}

impl Gate {
    /// The secrets are made at start: an open challenge does not outlive a restart.
    pub fn new(work: Work, rng: &mut impl Rng) -> Self {
        let mut secret = || {
            (0..32)
                .map(|_| format!("{:02x}", rng.random::<u8>()))
                .collect::<String>()
        };
        Self {
            work,
            secret: secret(),
            key_secret: secret(),
            used: HashMap::new(),
        }
    }

    pub fn challenge(&self, rng: &mut impl Rng, now: i64) -> Result<Challenge, String> {
        let options = CreateChallengeOptions {
            algorithm: ALGORITHM.to_string(),
            cost: self.work.cost,
            counter: Some(rng.random_range(self.work.counter.0..=self.work.counter.1)),
            expires_at: Some(now + LIFETIME_S),
            hmac_signature_secret: Some(self.secret.clone()),
            hmac_key_signature_secret: Some(self.key_secret.clone()),
            ..Default::default()
        };
        create_challenge(options).map_err(|e| e.to_string())
    }

    /// Whether `payload` (the widget's base64 JSON) solves a challenge of
    /// this server not used before; it is used up either way.
    pub fn redeem(&mut self, payload: &str, now: i64) -> bool {
        self.used.retain(|_, expires| *expires >= now);
        let Some(payload) = BASE64
            .decode(payload.trim())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Payload>(&bytes).ok())
        else {
            return false;
        };
        let Some(signature) = payload.challenge.signature.clone() else {
            return false;
        };
        if self.used.contains_key(&signature) {
            return false;
        }
        let options = VerifySolutionOptions {
            hmac_key_signature_secret: Some(self.key_secret.clone()),
            ..VerifySolutionOptions::new(&payload.challenge, &payload.solution, &self.secret)
        };
        // Remembered only once checked: then the signature is this
        // server's, and its expiry the one this server gave.
        if !verify_solution(options).is_ok_and(|result| result.verified) {
            return false;
        }
        let expires = payload.challenge.parameters.expires_at.unwrap_or(now);
        self.used.insert(signature, expires);
        true
    }
}

/// What the widget sends for `challenge` solved: for tests and tooling.
pub fn solve(challenge: &Challenge) -> Result<String, String> {
    let solution = altcha::solve_challenge(altcha::SolveChallengeOptions::new(challenge))
        .map_err(|e| e.to_string())?
        .ok_or("no solution within the challenge's range")?;
    let payload = Payload {
        challenge: challenge.clone(),
        solution,
    };
    let json = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    Ok(BASE64.encode(json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate::new(Work::TRIVIAL, &mut rand::rng())
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    #[test]
    fn a_solved_challenge_lets_one_login_through() {
        let mut gate = gate();
        let payload = solve(&gate.challenge(&mut rand::rng(), now()).unwrap()).unwrap();
        assert!(gate.redeem(&payload, now()));
        assert!(!gate.redeem(&payload, now()), "the same solution again");
    }

    #[test]
    fn another_servers_or_a_doctored_challenge_is_refused() {
        let mut gate = gate();
        let other = Gate::new(Work::TRIVIAL, &mut rand::rng());
        let foreign = solve(&other.challenge(&mut rand::rng(), now()).unwrap()).unwrap();
        assert!(!gate.redeem(&foreign, now()));
        let mut challenge = gate.challenge(&mut rand::rng(), now()).unwrap();
        challenge.parameters.cost = 0;
        assert!(!gate.redeem(&solve(&challenge).unwrap(), now()));
        let mut unsigned = gate.challenge(&mut rand::rng(), now()).unwrap();
        unsigned.signature = None;
        assert!(!gate.redeem(&solve(&unsigned).unwrap(), now()));
    }

    #[test]
    fn a_challenge_not_of_this_server_is_not_remembered() {
        // Remembered before the check, a forged one with a huge signature
        // and an expiry far ahead would stay in memory for good.
        let mut gate = gate();
        let mut forged = gate.challenge(&mut rand::rng(), now()).unwrap();
        forged.parameters.expires_at = Some(i64::MAX);
        forged.signature = Some("f".repeat(10_000));
        for _ in 0..3 {
            assert!(!gate.redeem(&solve(&forged).unwrap(), now()));
        }
        assert!(gate.used.is_empty());
    }

    #[test]
    fn an_expired_challenge_or_no_payload_is_refused() {
        let mut gate = gate();
        let stale = solve(
            &gate
                .challenge(&mut rand::rng(), now() - LIFETIME_S - 1)
                .unwrap(),
        )
        .unwrap();
        assert!(!gate.redeem(&stale, now()));
        for junk in ["", "not base64!", &BASE64.encode("{}")] {
            assert!(!gate.redeem(junk, now()), "{junk}");
        }
    }

    #[test]
    fn used_solutions_are_forgotten_once_they_would_have_expired() {
        let mut gate = gate();
        let payload = solve(&gate.challenge(&mut rand::rng(), now()).unwrap()).unwrap();
        assert!(gate.redeem(&payload, now()));
        gate.redeem("", now() + LIFETIME_S + 1);
        assert!(gate.used.is_empty());
    }

    #[test]
    fn a_used_solution_is_kept_until_the_second_it_expires() {
        let mut gate = gate();
        let at = now();
        let payload = solve(&gate.challenge(&mut rand::rng(), at).unwrap()).unwrap();
        assert!(gate.redeem(&payload, at));
        assert!(!gate.redeem(&payload, at + LIFETIME_S), "still used");
    }
}
