//! Shared proxy per device: coalesced GETs (single-flight), 1.5 s GET cache,
//! and panel login session token kept per device on the server.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use power_core::remote::{self, TunnelRequest};
use tokio::sync::{mpsc, oneshot, watch};

use crate::ONLINE;

mod proxy;

pub(crate) use proxy::{answer_to_response, change, relay, split_head};

/// How long a successful GET answer is kept in cache.
pub const CACHE_TTL: Duration = Duration::from_millis(1500);

/// Threshold for a device to be considered "alive" (checked in recently).
pub const ALIVE_LIMIT: Duration = Duration::from_secs(90 * 60);

/// Decides device status: session if polling, alive if seen within 90 minutes, offline otherwise.
pub fn device_status(online: bool, seen: Duration) -> &'static str {
    if online {
        "session"
    } else if seen <= ALIVE_LIMIT {
        "alive"
    } else {
        "offline"
    }
}

/// A browser request waiting on the device: told when the device takes it,
/// then given the answer. Dropping it tells the browser the session ended.
pub struct Pending {
    pub taken: Option<oneshot::Sender<()>>,
    pub answer: oneshot::Sender<Answer>,
    pub waiters: Arc<AtomicUsize>,
}

/// The device's answer: status, headers, body.
#[derive(Clone)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

#[derive(Clone)]
pub enum RelayOutcome {
    Answer(Answer),
    Ended,
    Timeout,
}

/// Recent answers to reads. Every change bumps `generation`, so an answer
/// asked for before a change is never kept after it.
#[derive(Default)]
pub struct Cache {
    generation: u64,
    answers: HashMap<String, (Answer, Instant)>,
}

impl Cache {
    fn fresh(&self, path: &str) -> Option<Answer> {
        let (answer, at) = self.answers.get(path)?;
        (at.elapsed() < CACHE_TTL).then(|| answer.clone())
    }

    /// Keeps `answer` to a read asked for in `generation`, if nothing changed since.
    fn keep(&mut self, generation: u64, path: &str, answer: &Answer) {
        if generation == self.generation {
            self.answers.retain(|_, (_, at)| at.elapsed() < CACHE_TTL);
            self.answers
                .insert(path.to_string(), (answer.clone(), Instant::now()));
        }
    }

    fn drop_all(&mut self) {
        self.answers.clear();
        self.generation += 1;
    }
}

pub struct Flight {
    pub rid: String,
    /// The cache generation when it was asked for.
    pub generation: u64,
    pub tx: watch::Sender<Option<RelayOutcome>>,
    pub rx: watch::Receiver<Option<RelayOutcome>>,
    pub waiters: Arc<AtomicUsize>,
}

pub struct WaiterGuard(pub Arc<AtomicUsize>);

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One device's session plumbing.
pub struct Link {
    pub jobs: mpsc::UnboundedSender<TunnelRequest>,
    pub inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<TunnelRequest>>,
    pub bodies: Mutex<HashMap<String, Bytes>>,
    pub waiting: Mutex<HashMap<String, Pending>>,
    pub last_poll: Mutex<Option<Instant>>,
    /// The owner ended the session; the device's next poll learns it.
    pub ending: AtomicBool,
    /// Counts the device's starts: a poll from before the last one is
    /// left by a device that restarted, and nobody reads its answer.
    pub starts: AtomicU64,
    /// Wakes a poll in progress when the session ends.
    pub ended: tokio::sync::Notify,
    pub panel_session: Mutex<Option<String>>,
    pub view: Mutex<Option<String>>,
    pub cache: Mutex<Cache>,
    pub flights: Mutex<HashMap<String, Arc<Flight>>>,
}

impl Default for Link {
    fn default() -> Self {
        Self::new()
    }
}

impl Link {
    pub fn new() -> Self {
        let (jobs, inbox) = mpsc::unbounded_channel();
        Self {
            jobs,
            inbox: tokio::sync::Mutex::new(inbox),
            bodies: Mutex::default(),
            waiting: Mutex::default(),
            last_poll: Mutex::default(),
            ending: AtomicBool::new(false),
            starts: AtomicU64::new(0),
            ended: tokio::sync::Notify::new(),
            panel_session: Mutex::default(),
            view: Mutex::default(),
            cache: Mutex::default(),
            flights: Mutex::default(),
        }
    }

    pub fn polled(&self) {
        *self
            .last_poll
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// Ends the session: offline at once, every waiting browser let go, and
    /// the device told at its poll.
    pub fn end(&self) {
        *self
            .last_poll
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.bodies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.ending.store(true, Ordering::SeqCst);
        self.ended.notify_waiters();
        self.drop_cache();
        *self.view.lock().unwrap_or_else(PoisonError::into_inner) = None;
        for (_, flight) in self
            .flights
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
        {
            flight.tx.send_replace(Some(RelayOutcome::Ended));
        }
    }

    /// Marks a request taken by the device; `false` when no browser waits for it.
    pub fn take(&self, rid: &str) -> bool {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        match waiting.get_mut(rid) {
            Some(pending) => {
                if pending.waiters.load(Ordering::SeqCst) == 0 {
                    return false;
                }
                if let Some(taken) = pending.taken.take() {
                    if taken.send(()).is_err() {
                        eprintln!("relay: nobody waits to hear the request was taken");
                    }
                }
                true
            }
            None => false,
        }
    }

    pub fn online(&self) -> bool {
        self.last_poll
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|at| at.elapsed() < ONLINE)
    }

    /// Updates stored panel session cookie from a Set-Cookie header value.
    pub fn update_panel_session(&self, set_cookie: &str) {
        let mut parts = set_cookie.split(';');
        let Some(first) = parts.next() else { return };
        let Some((name, val)) = first.split_once('=') else {
            return;
        };
        if name.trim() != remote::PANEL_COOKIE {
            return;
        }
        let val = val.trim();
        let max_age_zero = parts.any(|part| {
            part.trim()
                .split_once('=')
                .is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("max-age") && v.trim() == "0")
        });
        let mut session = self
            .panel_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if val.is_empty() || max_age_zero {
            *session = None;
        } else {
            *session = Some(val.to_string());
        }
    }

    pub fn drop_cache(&self) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drop_all();
    }

    pub fn set_view(&self, view: Option<String>) {
        *self.view.lock().unwrap_or_else(PoisonError::into_inner) = view;
    }

    pub fn get_view(&self) -> Option<String> {
        self.view
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_status_at_threshold() {
        let ninety_mins = Duration::from_secs(90 * 60);
        let ninety_mins_and_one_sec = ninety_mins + Duration::from_secs(1);

        // In a session, status is always "session"
        assert_eq!(device_status(true, Duration::ZERO), "session");
        assert_eq!(device_status(true, ninety_mins), "session");
        assert_eq!(device_status(true, ninety_mins_and_one_sec), "session");

        // Out of session: alive at most 90 minutes ago
        assert_eq!(device_status(false, Duration::ZERO), "alive");
        assert_eq!(device_status(false, ninety_mins), "alive");

        // Offline when longer than 90 minutes
        assert_eq!(device_status(false, ninety_mins_and_one_sec), "offline");
        assert_eq!(
            device_status(false, Duration::from_secs(24 * 3600)),
            "offline"
        );
    }

    /// The panel session `link` keeps after the device set `set_cookie`.
    fn kept(link: &Link, set_cookie: &str) -> Option<String> {
        link.update_panel_session(set_cookie);
        link.panel_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[test]
    fn the_panel_session_follows_the_devices_set_cookie() {
        let link = Link::new();
        let cookie = remote::PANEL_COOKIE;
        assert_eq!(
            kept(&link, &format!("{cookie}=a; Max-Age=60")),
            Some("a".into())
        );
        assert_eq!(
            kept(&link, &format!("{cookie}=b; Version=0")),
            Some("b".into())
        );
        assert_eq!(kept(&link, &format!("{cookie}=c; max-age=0")), None);
        assert_eq!(kept(&link, &format!("{cookie}=d")), Some("d".into()));
        assert_eq!(kept(&link, &format!("{cookie}=")), None);
        assert_eq!(kept(&link, "other=e"), None, "another cookie leaves it");
    }
}
