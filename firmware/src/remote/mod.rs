//! Remote support (see power_core::remote): check-ins with the owner's server
//! and, in a session, requests to this panel relayed from there. The panel's
//! own web server answers them over loopback, so every page and API call,
//! firmware uploads included, works remotely exactly as it does at home.

use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use embedded_svc::http::client::Client;
use embedded_svc::http::Method as HttpMethod;
use embedded_svc::io::{Read, Write};
use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::timer::EspTaskTimerService;
use power_core::api::Link;
use power_core::remote::trial::{trial_step, TrialStep, TRIAL_MS};
use power_core::remote::{
    self, Due, Identity, Next, Phase, RemoteSettings, Schedule, Server, Silence,
};
use power_core::startup::Step;
use serde_json::json;

use crate::settings::Settings;
use crate::status::{now_ms, Status};

/// Longer than the server holds a long poll.
const SERVER_TIMEOUT: Duration = Duration::from_secs(40);
/// A firmware upload through loopback writes flash as it goes.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(90);
const NO_WIFI_RETRY_MS: u64 = 60_000;
const FAILED_POLL_RETRY_MS: u64 = 5_000;
/// How often the first check-in looks whether its turn has come.
const STARTUP_LOOK_MS: u64 = 250;
/// Polls failing in a row before the session is given up.
const FAILURES_TO_END: u32 = 3;
const MAX_ANSWER: usize = 4096;
/// How often the last-resort restart looks at the server's silence.
const SILENCE_LOOK: Duration = Duration::from_secs(10 * 60);

mod relay;
use crate::locks::held;
pub use relay::key as relay_key;
use relay::serve;

type HttpClient = Client<EspHttpConnection>;

/// The open session's connection to the server, kept between polls, and
/// the polls that failed in a row.
#[derive(Default)]
struct Session {
    client: Option<HttpClient>,
    failures: u32,
}

struct State {
    schedule: Schedule,
    error: Option<String>,
    last_contact_ms: Option<u64>,
    /// Counts the asks from outside (settings, connect, end): a sleep that
    /// began after the one it saw last does not miss the next.
    wakes: u32,
    /// A server chosen over remote support, held but not yet stored.
    trial: Option<Trial>,
}

/// Since when a server change is on trial, and the settings before it.
struct Trial {
    started_ms: u64,
    before: RemoteSettings,
}

#[derive(Clone)]
pub struct Remote {
    shared: Arc<(Mutex<State>, Condvar)>,
    settings: Arc<Settings>,
    status: Arc<Status>,
}

impl Remote {
    pub fn start(settings: Arc<Settings>, status: Arc<Status>) -> anyhow::Result<Self> {
        let schedule = Schedule::new(settings.remote().enabled, now_ms());
        let state = State {
            schedule,
            error: None,
            last_contact_ms: None,
            wakes: 0,
            trial: None,
        };
        let remote = Self {
            shared: Arc::new((Mutex::new(state), Condvar::new())),
            settings,
            status,
        };
        let worker = remote.clone();
        // TLS handshakes need a large stack.
        crate::tasks::spawn("remote", 8 * 1024, move || {
            crate::tasks::keep_running(|| worker.clone().run())
        })?;
        remote.watch_silence()?;
        Ok(remote)
    }

    /// The last resort (see `RESTART_AFTER_SILENCE_MS`): a timer, so that it
    /// fires even when the remote thread hangs or is gone.
    fn watch_silence(&self) -> anyhow::Result<()> {
        let remote = self.clone();
        let mut restarting = false;
        let timer = EspTaskTimerService::new()?.timer(move || {
            if restarting || !remote.silence().restart_due(now_ms()) {
                return;
            }
            restarting = true;
            let (settings, status) = (remote.settings.clone(), remote.status.clone());
            // The timer task's stack is small: the restart writes settings.
            let spawned = crate::tasks::spawn("restart", 4 * 1024, move || {
                crate::web::planned_restart(&settings, &status);
            });
            if let Err(error) = spawned {
                // Short of memory, likely why it went silent: restart
                // here, the power states not kept.
                log::error!("remote: restart after silence: {error}");
                esp_idf_svc::hal::reset::restart();
            }
        })?;
        timer.every(SILENCE_LOOK)?;
        // Checks for as long as the device runs.
        std::mem::forget(timer);
        Ok(())
    }

    fn silence(&self) -> Silence {
        Silence {
            server_on: self.settings.remote().active_server().is_some(),
            linked: matches!(self.status.link(), Link::Connected { .. }),
            last_contact_ms: self.lock().last_contact_ms,
        }
    }

    /// Whether the server has answered since this start.
    pub fn reached(&self) -> bool {
        self.lock().last_contact_ms.is_some()
    }

    /// For the panel.
    pub fn view(&self) -> serde_json::Value {
        let settings = self.settings.remote();
        let now = now_ms();
        let state = self.lock();
        let (phase, next_in_s) = match state.schedule.phase() {
            Phase::Off => ("off", None),
            Phase::Waiting { at_ms } => ("waiting", Some(at_ms.saturating_sub(now) / 1000)),
            Phase::Session { .. } => ("session", None),
        };
        json!({
            "id": self.settings.identity().map(|identity| identity.id).unwrap_or_else(|_| Identity::hardware_id(crate::mac())),
            "enabled": settings.enabled,
            "server": settings.server.as_ref().map(Server::as_str),
            "phase": phase,
            "next_in_s": next_in_s,
            "last_contact_s": state.last_contact_ms.map(|at| now.saturating_sub(at) / 1000),
            "error": state.error,
        })
    }

    /// The settings changed (and were stored: a trial is over).
    pub fn reconfigure(&self) {
        let enabled = self.settings.remote().enabled;
        self.wake(|state| {
            state.trial = None;
            state.schedule.set_enabled(enabled, now_ms());
            state.error = None;
        });
    }

    /// Another server, chosen over remote support: held, and stored only
    /// once it answers; `TRIAL_MS` without that and the one before is back
    /// (power_core::remote::trial). A restart meanwhile goes back too.
    pub fn try_server(&self, settings: RemoteSettings) {
        self.wake(|state| {
            let before = match state.trial.take() {
                Some(trial) => trial.before,
                None => self.settings.remote(),
            };
            self.settings.hold_remote(settings);
            let now = now_ms();
            state.trial = Some(Trial {
                started_ms: now,
                before,
            });
            state.schedule.check_in_again(now);
            state.error = None;
        });
    }

    /// Ends a trial the server decided: stored once it answered, else the
    /// settings before it back.
    fn settle_trial(&self) {
        let mut state = self.lock();
        let Some(trial) = &state.trial else { return };
        let now = now_ms();
        match trial_step(trial.started_ms, now, state.last_contact_ms) {
            TrialStep::Wait => {}
            TrialStep::Keep => {
                state.trial = None;
                drop(state);
                if let Err(error) = self.settings.save_remote(self.settings.remote()) {
                    log::error!("remote: storing the server on trial: {error}");
                }
            }
            TrialStep::GoBack => {
                if let Some(trial) = state.trial.take() {
                    self.settings.hold_remote(trial.before);
                }
                state.schedule.check_in_again(now);
                state.error = Some("новий сервер не відповів: повернуто попередній".into());
            }
        }
    }

    pub fn connect_now(&self) {
        self.wake(|state| state.schedule.connect_now(now_ms()));
    }

    pub fn end(&self) {
        self.wake(|state| state.schedule.end(now_ms()));
    }

    /// A panic of the remote thread leaves `State` whole: each change of it
    /// is a single assignment.
    fn lock(&self) -> MutexGuard<'_, State> {
        held(&self.shared.0)
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
    }

    /// A change from outside the remote thread, which wakes it.
    fn wake(&self, change: impl FnOnce(&mut State)) {
        self.update(|state| {
            change(state);
            state.wakes = state.wakes.wrapping_add(1);
        });
        self.shared.1.notify_all();
    }

    /// Sleeps for `ms` (`None`: for as long as it takes) unless woken since
    /// `wakes` was seen.
    /// A trial cuts the sleep short to be settled in time.
    fn sleep(&self, ms: Option<u64>, wakes: u32) {
        let state = self.lock();
        let trial_left = state
            .trial
            .as_ref()
            .map(|trial| (trial.started_ms + TRIAL_MS).saturating_sub(now_ms()));
        let ms = match (ms, trial_left) {
            (Some(ms), Some(left)) => Some(ms.min(left)),
            (ms, left) => ms.or(left),
        };
        let asleep = |state: &mut State| state.wakes == wakes;
        match ms {
            Some(ms) => drop(
                self.shared
                    .1
                    .wait_timeout_while(state, Duration::from_millis(ms), asleep)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            None => drop(
                self.shared
                    .1
                    .wait_while(state, asleep)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
        }
    }

    fn record(&self, result: &Result<(), String>) {
        self.update(|state| match result {
            Ok(()) => {
                state.error = None;
                state.last_contact_ms = Some(now_ms());
                self.status.server_answered();
            }
            Err(error) => state.error = Some(error.clone()),
        });
    }

    fn run(self) {
        let mut session = Session::default();
        loop {
            self.settle_trial();
            let Some((server, identity, due)) = self.next(&mut session) else {
                continue;
            };
            if due == Due::CheckIn {
                self.check_in_now(&server, &identity);
            } else {
                self.poll_once(&mut session, &server, &identity);
            }
        }
    }

    /// What is due now with whom; `None` after sleeping while nothing is,
    /// or while there is no Wi-Fi, and then no session is kept.
    fn next(&self, session: &mut Session) -> Option<(Server, Identity, Due)> {
        let (due, wakes) = {
            let mut state = self.lock();
            (state.schedule.due(now_ms()), state.wakes)
        };
        let server = self.settings.remote().active_server().cloned();
        let (Some(server), Due::CheckIn | Due::Poll) = (server, due) else {
            session.client = None;
            self.sleep(
                match due {
                    Due::Sleep { ms } => Some(ms),
                    _ => None,
                },
                wakes,
            );
            return None;
        };
        if !matches!(self.status.link(), Link::Connected { .. }) {
            session.client = None;
            self.sleep(Some(NO_WIFI_RETRY_MS), wakes);
            return None;
        }
        if due == Due::CheckIn && !self.status.startup().may(Step::Server) {
            // Wi-Fi and the BMS first: one connection setting up at a time.
            self.sleep(Some(STARTUP_LOOK_MS), wakes);
            return None;
        }
        match self.settings.identity() {
            Ok(identity) => Some((server, identity, due)),
            Err(error) => {
                self.record(&Err(format!("не вдалося зберегти ідентифікатор: {error}")));
                self.sleep(Some(NO_WIFI_RETRY_MS), wakes);
                None
            }
        }
    }

    fn check_in_now(&self, server: &Server, identity: &Identity) {
        let answer = self.check_in(server, identity);
        self.record(&answer.as_ref().map(|_| ()).map_err(Clone::clone));
        self.update(|state| {
            state
                .schedule
                .checked_in(answer.map_err(|_| remote::RemoteError::BadAnswer), now_ms())
        });
        self.status.startup().done(Step::Server);
    }

    /// One long poll of the session, and what it brings.
    fn poll_once(&self, session: &mut Session, server: &Server, identity: &Identity) {
        let client = match &mut session.client {
            Some(client) => client,
            None => match new_client(true) {
                Ok(client) => session.client.insert(client),
                Err(error) => {
                    self.record(&Err(error));
                    self.update(|state| state.schedule.end(now_ms()));
                    return;
                }
            },
        };
        match poll(client, server, identity) {
            Ok(next) => {
                session.failures = 0;
                self.record(&Ok(()));
                if !self.follow(next, client, server, identity) {
                    session.client = None;
                }
            }
            Err(error) => self.poll_failed(session, error),
        }
    }

    /// Acts on what a poll brought; whether the session's client goes on.
    fn follow(
        &self,
        next: Next,
        client: &mut HttpClient,
        server: &Server,
        identity: &Identity,
    ) -> bool {
        match next {
            Next::Wait => true,
            Next::End => {
                self.update(|state| state.schedule.end(now_ms()));
                false
            }
            Next::Request(request) => {
                let served = serve(client, server, identity, &request);
                if let Err(error) = &served {
                    log::warn!("remote {} {}: {error}", request.rid, request.path);
                }
                self.update(|state| state.schedule.used(now_ms()));
                served.is_ok()
            }
        }
    }

    /// A failed poll: the session's client is dropped, and after
    /// `FAILURES_TO_END` in a row the session too.
    fn poll_failed(&self, session: &mut Session, error: String) {
        log::warn!("remote poll: {error}");
        session.client = None;
        session.failures += 1;
        self.record(&Err(error));
        if session.failures >= FAILURES_TO_END {
            session.failures = 0;
            self.update(|state| state.schedule.end(now_ms()));
        } else {
            let wakes = self.lock().wakes;
            self.sleep(Some(FAILED_POLL_RETRY_MS), wakes);
        }
    }

    fn check_in(&self, server: &Server, identity: &Identity) -> Result<remote::CheckIn, String> {
        let mut client = new_client(true)?;
        let version = crate::ota::running().version;
        let start = self.lock().schedule.starting();
        let note = run_note();
        let body = self.settings.with_messages(|messages| {
            remote::checkin_form(
                messages.device_name(),
                &version,
                &crate::network::setup_login().ssid,
                start,
                &note,
            )
        });
        let length = body.len().to_string();
        let mut headers = identity.headers().to_vec();
        headers.extend([
            ("content-type", "application/x-www-form-urlencoded"),
            ("content-length", length.as_str()),
        ]);
        let url = server.url("/device/checkin");
        let (status, answer) = (|| {
            let mut request = client.post(&url, &headers)?;
            request.write_all(body.as_bytes())?;
            let mut response = request.submit()?;
            let status = response.status();
            anyhow::Ok((status, read_all(&mut response, MAX_ANSWER)?))
        })()
        .map_err(|e| format!("немає зв'язку з сервером ({e})"))?;
        remote::checkin_answer(status, &String::from_utf8_lossy(&answer)).map_err(|e| e.to_string())
    }
}

/// What every check-in of this run tells the device's journal on the
/// server: this run's number, why the device started, and how the run
/// before crashed, if it did. The server makes a new entry of a note that
/// differs from the last, so the number keeps two runs apart while a
/// retried check-in or remote support switched on again add none.
fn run_note() -> String {
    static RUN: LazyLock<u16> = LazyLock::new(|| {
        let mut random = [0u8; 2];
        // SAFETY: fills the buffer it is given, of the length given.
        unsafe { esp_idf_svc::sys::esp_fill_random(random.as_mut_ptr().cast(), random.len()) };
        u16::from_le_bytes(random)
    });
    let reason = esp_idf_svc::hal::reset::ResetReason::get();
    let run = *RUN;
    match crate::crash::take() {
        Some(crash) => format!("запуск {run:04x}: {reason:?}\nпадіння: {crash}"),
        None => format!("запуск {run:04x}: {reason:?}"),
    }
}

fn new_client(tls: bool) -> Result<HttpClient, String> {
    let connection = EspHttpConnection::new(&Configuration {
        crt_bundle_attach: tls.then_some(esp_idf_svc::sys::esp_crt_bundle_attach),
        timeout: Some(if tls { SERVER_TIMEOUT } else { LOCAL_TIMEOUT }),
        ..Default::default()
    })
    .map_err(|e| format!("HTTP-клієнт: {e}"))?;
    Ok(Client::wrap(connection))
}

fn poll(client: &mut HttpClient, server: &Server, identity: &Identity) -> Result<Next, String> {
    let (url, headers) = (server.url("/device/next"), identity.headers());
    let (status, answer) = (|| {
        let mut response = client.request(HttpMethod::Get, &url, &headers)?.submit()?;
        let status = response.status();
        anyhow::Ok((status, read_all(&mut response, MAX_ANSWER)?))
    })()
    .map_err(|e| format!("немає зв'язку з сервером ({e})"))?;
    remote::next_answer(status, &String::from_utf8_lossy(&answer)).map_err(|e| e.to_string())
}

fn read_all(
    reader: &mut impl Read<Error = impl std::fmt::Debug>,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = reader
            .read(&mut chunk)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        if read == 0 {
            return Ok(bytes);
        }
        anyhow::ensure!(bytes.len() + read <= limit, "відповідь завелика");
        bytes.extend_from_slice(&chunk[..read]);
    }
}
