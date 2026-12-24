//! Optional password for the web page. Only a salted hash is stored; a
//! successful login opens a session identified by a random cookie.

use std::fmt;

use sha2::{Digest, Sha256};

use crate::form;
use crate::outbox::Outbox;

const HASH_ROUNDS: u32 = 2_000;
const COOKIE: &str = "session";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    Length,
    Mismatch,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AuthError::Length => "Пароль має бути від 4 до 64 символів.",
            AuthError::Mismatch => "Паролі не збігаються.",
        })
    }
}

/// A password being set: typed twice on the page, or built in (see `preset`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPassword(String);

impl NewPassword {
    pub fn parse(password: &str) -> Result<Self, AuthError> {
        if !(4..=64).contains(&password.chars().count()) {
            return Err(AuthError::Length);
        }
        Ok(Self(password.to_string()))
    }

    /// Reads `password` and `confirm`.
    pub fn from_form(body: &str) -> Result<Self, AuthError> {
        let fields = form::parse(body);
        let password = Self::parse(form::field(&fields, "password"))?;
        if password.0 != form::field(&fields, "confirm") {
            return Err(AuthError::Mismatch);
        }
        Ok(password)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordHash {
    salt: [u8; 16],
    hash: [u8; 32],
}

impl PasswordHash {
    pub fn new(password: &NewPassword, salt: [u8; 16]) -> Self {
        Self {
            salt,
            hash: digest(&salt, &password.0),
        }
    }

    pub fn verify(&self, attempt: &str) -> bool {
        let candidate = digest(&self.salt, attempt);
        // Compare every byte so timing does not reveal how much matched.
        candidate
            .iter()
            .zip(&self.hash)
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
    }

    /// `salt$hash` in hex.
    pub fn to_stored(&self) -> String {
        format!("{}${}", hex(&self.salt), hex(&self.hash))
    }

    pub fn from_stored(stored: &str) -> Option<Self> {
        let (salt, hash) = stored.split_once('$')?;
        Some(Self {
            salt: unhex(salt)?,
            hash: unhex(hash)?,
        })
    }

    /// What keeps the owner's choice: the password, or "" once removed. A
    /// removed one stays removed even when the build brings a password.
    pub fn to_kept(password: Option<&Self>) -> String {
        password.map(Self::to_stored).unwrap_or_default()
    }

    /// The password in force given what was kept (`None`: never chosen,
    /// so the one built in, if any).
    pub fn from_kept(kept: Option<&str>, built_in: Option<Self>) -> Option<Self> {
        match kept {
            None => built_in,
            Some(kept) => Self::from_stored(kept),
        }
    }
}

/// Whether the panel starts with the setup network's password: on a fresh
/// install only (no password ever chosen, none built in, no network known
/// yet). A device already in use stays as its owner left it.
pub fn starts_with_setup_password(kept: Option<&str>, built_in: bool, wifi_known: bool) -> bool {
    kept.is_none() && !built_in && !wifi_known
}

/// Open sessions; the oldest is dropped when there are too many.
pub struct Sessions {
    tokens: Outbox<String>,
}

impl Sessions {
    pub fn new(capacity: usize) -> Self {
        Self {
            tokens: Outbox::new(capacity),
        }
    }

    /// Opens a session and returns its `Set-Cookie` value.
    pub fn open(&mut self, random: [u8; 16]) -> String {
        let token = hex(&random);
        self.tokens.push(token.clone());
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict")
    }

    /// Whether the request's `Cookie` header carries an open session.
    pub fn is_open(&self, cookie_header: Option<&str>) -> bool {
        session_token(cookie_header).is_some_and(|token| self.tokens.iter().any(|t| t == token))
    }

    pub fn close(&mut self, cookie_header: Option<&str>) {
        if let Some(token) = session_token(cookie_header) {
            self.tokens.retain(|t| t != token);
        }
    }

    pub fn close_all(&mut self) {
        self.tokens.retain(|_| false);
    }
}

/// Whether a change asked of the panel comes from its own page: a page on
/// another site, open in the owner's browser at home, can send the panel
/// forms too (and the browser sends the owner's cookie with them). Browsers
/// name the page in `Origin`; without it the request is no page elsewhere.
pub fn same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    match (origin, host) {
        (None, _) => true,
        (Some(origin), Some(host)) => origin.strip_prefix("http://") == Some(host),
        (Some(_), None) => false,
    }
}

/// `Set-Cookie` value that removes the session cookie.
pub fn expired_cookie() -> String {
    format!("{COOKIE}=; Path=/; Max-Age=0")
}

fn session_token(cookie_header: Option<&str>) -> Option<&str> {
    cookie_header?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value)
}

/// Iterated SHA-256 of salt and password; slows down guessing a stolen hash.
fn digest(salt: &[u8; 16], password: &str) -> [u8; 32] {
    let mut hash: [u8; 32] = Sha256::new()
        .chain_update(salt)
        .chain_update(password)
        .finalize()
        .into();
    for _ in 1..HASH_ROUNDS {
        hash = Sha256::new()
            .chain_update(salt)
            .chain_update(hash)
            .finalize()
            .into();
    }
    hash
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SALT: [u8; 16] = [7; 16];

    fn new_password(password: &str) -> NewPassword {
        NewPassword::from_form(&form::encode(&[
            ("password", password),
            ("confirm", password),
        ]))
        .unwrap()
    }

    fn cookie_of(set_cookie: &str) -> String {
        set_cookie.split(';').next().unwrap().to_string()
    }

    #[test]
    fn new_password_must_be_typed_twice_alike() {
        let body = form::encode(&[("password", "secret1"), ("confirm", "secret2")]);
        assert_eq!(NewPassword::from_form(&body), Err(AuthError::Mismatch));
    }

    #[test]
    fn new_password_length_is_checked() {
        for bad in ["", "abc", &"я".repeat(65)] {
            let body = form::encode(&[("password", bad), ("confirm", bad)]);
            assert_eq!(
                NewPassword::from_form(&body),
                Err(AuthError::Length),
                "{bad}"
            );
        }
        assert!(NewPassword::from_form(&form::encode(&[
            ("password", "abcd"),
            ("confirm", "abcd")
        ]))
        .is_ok());
    }

    #[test]
    fn hash_verifies_only_the_right_password() {
        let hash = PasswordHash::new(&new_password("секрет"), SALT);
        assert!(hash.verify("секрет"));
        assert!(!hash.verify("секрет "));
        assert!(!hash.verify(""));
    }

    #[test]
    fn a_stored_hash_two_bytes_off_rejects_the_password() {
        let stored = PasswordHash::new(&new_password("secret"), SALT).to_stored();
        // The same change in two bytes: their differences cancel when XORed.
        let mut bytes = stored.into_bytes();
        let flip = |b: &mut u8| {
            let nibble = char::from(*b).to_digit(16).unwrap() ^ 1;
            *b = char::from_digit(nibble, 16).unwrap() as u8;
        };
        flip(&mut bytes[32 + 1 + 1]);
        flip(&mut bytes[32 + 1 + 3]);
        let stored = String::from_utf8(bytes).unwrap();
        let near = PasswordHash::from_stored(&stored).unwrap();
        assert!(!near.verify("secret"));
    }

    #[test]
    fn salt_changes_the_hash() {
        let a = PasswordHash::new(&new_password("secret"), SALT);
        let b = PasswordHash::new(&new_password("secret"), [8; 16]);
        assert_ne!(a.to_stored(), b.to_stored());
    }

    #[test]
    fn stored_form_round_trips_and_hides_the_password() {
        let hash = PasswordHash::new(&new_password("secret"), SALT);
        let stored = hash.to_stored();
        assert!(!stored.contains("secret"));
        assert_eq!(stored.len(), 32 + 1 + 64);
        assert_eq!(PasswordHash::from_stored(&stored), Some(hash));
    }

    #[test]
    fn a_built_in_password_holds_until_the_owner_sets_or_removes_one() {
        let built_in = PasswordHash::new(&new_password("installer"), SALT);
        let own = PasswordHash::new(&new_password("owner"), [8; 16]);
        assert_eq!(
            PasswordHash::from_kept(None, Some(built_in.clone())),
            Some(built_in.clone())
        );
        let kept = PasswordHash::to_kept(Some(&own));
        assert_eq!(
            PasswordHash::from_kept(Some(&kept), Some(built_in.clone())),
            Some(own)
        );
        let removed = PasswordHash::to_kept(None);
        assert_eq!(
            PasswordHash::from_kept(Some(&removed), Some(built_in)),
            None
        );
        assert_eq!(PasswordHash::from_kept(None, None), None);
    }

    #[test]
    fn broken_stored_value_is_rejected() {
        for bad in [
            "",
            "abc",
            "zz$zz",
            &format!("{}${}", "0".repeat(32), "0".repeat(63)),
        ] {
            assert_eq!(PasswordHash::from_stored(bad), None, "{bad}");
        }
    }

    #[test]
    fn opened_session_is_recognised_from_the_cookie_header() {
        let mut sessions = Sessions::new(4);
        let set_cookie = sessions.open([1; 16]);
        assert!(set_cookie.starts_with("session="));
        assert!(set_cookie.contains("HttpOnly"));
        let header = format!("theme=dark; {}", cookie_of(&set_cookie));
        assert!(sessions.is_open(Some(&header)));
        assert!(!sessions.is_open(Some("session=0101")));
        assert!(!sessions.is_open(Some("other=1")));
        assert!(!sessions.is_open(None));
    }

    #[test]
    fn closing_ends_one_or_all_sessions() {
        let mut sessions = Sessions::new(4);
        let a = cookie_of(&sessions.open([1; 16]));
        let b = cookie_of(&sessions.open([2; 16]));
        sessions.close(Some(&a));
        assert!(!sessions.is_open(Some(&a)));
        assert!(sessions.is_open(Some(&b)));
        sessions.close_all();
        assert!(!sessions.is_open(Some(&b)));
    }

    #[test]
    fn logging_out_empties_the_session_cookie_at_once() {
        assert_eq!(expired_cookie(), "session=; Path=/; Max-Age=0");
    }

    #[test]
    fn too_many_sessions_drop_the_oldest() {
        let mut sessions = Sessions::new(2);
        let first = cookie_of(&sessions.open([1; 16]));
        sessions.open([2; 16]);
        let third = cookie_of(&sessions.open([3; 16]));
        assert!(!sessions.is_open(Some(&first)));
        assert!(sessions.is_open(Some(&third)));
    }

    #[test]
    fn errors_read_as_the_page_shows_them() {
        assert_eq!(
            AuthError::Length.to_string(),
            "Пароль має бути від 4 до 64 символів."
        );
        assert_eq!(AuthError::Mismatch.to_string(), "Паролі не збігаються.");
    }

    #[test]
    fn only_a_fresh_install_starts_with_the_setup_password() {
        assert!(starts_with_setup_password(None, false, false));
        assert!(
            !starts_with_setup_password(Some(""), false, false),
            "removed by its owner"
        );
        assert!(!starts_with_setup_password(Some("kept"), false, false));
        assert!(
            !starts_with_setup_password(None, true, false),
            "one built in"
        );
        assert!(
            !starts_with_setup_password(None, false, true),
            "already in use"
        );
    }

    #[test]
    fn a_change_is_taken_from_the_panels_own_page_only() {
        let host = Some("192.168.1.20");
        assert!(same_origin(Some("http://192.168.1.20"), host));
        assert!(
            same_origin(None, host),
            "no Origin: not a browser's page elsewhere"
        );
        assert!(same_origin(
            Some("http://192.168.1.20:8080"),
            Some("192.168.1.20:8080")
        ));
        assert!(!same_origin(Some("http://evil.example"), host));
        assert!(!same_origin(Some("http://192.168.1.20.evil.example"), host));
        assert!(!same_origin(Some("null"), host));
        assert!(!same_origin(Some("https://192.168.1.20"), host));
        assert!(!same_origin(Some("http://192.168.1.20"), None));
    }
}
