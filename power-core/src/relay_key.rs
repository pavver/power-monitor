//! Telling a request the support server relayed from one made on the
//! device's own network. The device makes a random key at each start and
//! adds it to every request it relays; the relay builds those headers
//! itself, so nobody else can send the key. Some answers, like the saved
//! Wi-Fi password, are only for the relay: a phone on the open setup
//! network must not read the home network's password.

/// The header the relay adds.
pub const HEADER: &str = "x-relay-key";

pub struct RelayKey(String);

impl RelayKey {
    /// From 16 random bytes.
    pub fn new(random: [u8; 16]) -> Self {
        Self(random.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// The header's value.
    pub fn value(&self) -> &str {
        &self.0
    }

    /// Whether `given` is this key, compared in constant time.
    pub fn admits(&self, given: Option<&str>) -> bool {
        given.is_some_and(|given| {
            given.len() == self.0.len()
                && given
                    .bytes()
                    .zip(self.0.bytes())
                    .fold(0, |acc, (a, b)| acc | (a ^ b))
                    == 0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_key_itself_is_admitted() {
        let key = RelayKey::new([0xab; 16]);
        assert_eq!(key.value(), "ab".repeat(16));
        assert!(key.admits(Some(&"ab".repeat(16))));
        assert!(!key.admits(None));
        assert!(!key.admits(Some("")));
        assert!(!key.admits(Some(&"ab".repeat(15))));
        assert!(!key.admits(Some(&format!("{}ac", "ab".repeat(15)))));
        assert!(!key.admits(Some(&"ab".repeat(17))));
    }

    #[test]
    fn each_start_has_its_own_key() {
        let one = RelayKey::new([1; 16]);
        let other = RelayKey::new([2; 16]);
        assert!(!one.admits(Some(other.value())));
    }
}
