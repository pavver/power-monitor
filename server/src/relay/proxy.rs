//! The relay itself: a browser's call goes to the device through its
//! link, GETs in a shared flight with a short cache, and the answer back.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError};

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use power_core::remote::{self, TunnelRequest};
use tokio::sync::{oneshot, watch};

use crate::{cookie, random_hex, App, ANSWER, DEVICE_COOKIE, PICKUP};

use super::{Answer, Flight, Link, Pending, RelayOutcome, WaiterGuard};

/// Converts an Answer into an axum Response.
pub fn answer_to_response(answer: Answer) -> Response {
    let mut response = Response::new(Body::from(answer.body));
    *response.status_mut() = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
    for (name, value) in answer.headers {
        if let (Ok(name), Ok(value)) = (
            header::HeaderName::try_from(name),
            HeaderValue::try_from(value),
        ) {
            response.headers_mut().append(name, value);
        }
    }
    response
}

pub fn outcome_to_response(outcome: RelayOutcome, id: &str) -> Response {
    match outcome {
        RelayOutcome::Answer(answer) => answer_to_response(answer),
        RelayOutcome::Ended => Redirect::to(&format!("/admin?open={id}")).into_response(),
        RelayOutcome::Timeout => {
            (StatusCode::GATEWAY_TIMEOUT, "Пристрій не відповів.").into_response()
        }
    }
}

/// The header block and where the body starts.
pub fn split_head(body: &[u8]) -> Option<(String, usize)> {
    let end = if body.first() == Some(&b'\n') {
        0
    } else {
        body.windows(2).position(|w| w == b"\n\n")? + 1
    };
    Some((String::from_utf8_lossy(&body[..end]).into_owned(), end + 1))
}

/// Hands `job` to the device and waits for its answer: first for the
/// device to take it, then for the answer. `body` waits for the device too.
/// The panel session kept here goes with it.
async fn ask(
    link: &Link,
    mut job: TunnelRequest,
    body: Bytes,
    waiters: Arc<AtomicUsize>,
) -> RelayOutcome {
    job.cookie = link
        .panel_session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|token| format!("{}={token}", remote::PANEL_COOKIE));
    let rid = job.rid.clone();
    let (taken, picked) = oneshot::channel();
    let (answer, answered) = oneshot::channel();
    let pending = Pending {
        taken: Some(taken),
        answer,
        waiters,
    };
    link.waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(rid.clone(), pending);
    if !body.is_empty() {
        link.bodies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rid.clone(), body);
    }
    if link.jobs.send(job).is_err() {
        eprintln!("relay: the device's job queue is closed");
    }

    let result = match tokio::time::timeout(PICKUP, picked).await {
        Ok(Ok(())) => tokio::time::timeout(ANSWER, answered).await,
        Ok(Err(ended)) => Ok(Err(ended)),
        Err(busy) => Err(busy),
    };
    link.waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&rid);
    link.bodies
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&rid);
    match result {
        Ok(Ok(answer)) => RelayOutcome::Answer(answer),
        Ok(Err(_ended)) => RelayOutcome::Ended,
        Err(_) => RelayOutcome::Timeout,
    }
}

async fn run_flight(link: Arc<Link>, path: String, flight: Arc<Flight>) {
    let job = TunnelRequest {
        rid: flight.rid.clone(),
        method: remote::Method::Get,
        path: path.clone(),
        cookie: None,
        content_type: None,
        body_len: 0,
    };
    let outcome = ask(&link, job, Bytes::new(), Arc::clone(&flight.waiters)).await;
    if let RelayOutcome::Answer(answer) = &outcome {
        // Not a 504 "device did not answer"; and nothing from before an end or a change.
        if answer.status != 504 {
            link.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .keep(flight.generation, &path, answer);
        }
    }
    // Only its own: after an end a newer flight may have the path.
    let mut flights = link.flights.lock().unwrap_or_else(PoisonError::into_inner);
    if flights.get(&path).is_some_and(|f| Arc::ptr_eq(f, &flight)) {
        flights.remove(&path);
    }
    drop(flights);
    flight.tx.send_replace(Some(outcome));
}

/// The browser's request for the panel of the device the admin picked.
pub async fn relay(State(app): State<App>, request: Request) -> Response {
    let (id, link) = match picked(&app, request.headers()) {
        Ok(picked) => picked,
        Err(redirect) => return redirect.into_response(),
    };
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    match *request.method() {
        Method::GET => get(link, path, &id).await,
        Method::POST => post(link, path, &id, request).await,
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// The device picked by an admin and in a session, or where to go instead.
fn picked(app: &App, headers: &HeaderMap) -> Result<(String, Arc<Link>), Redirect> {
    let to_admin = || Redirect::to("/admin");
    if !app.is_admin(headers) {
        return Err(to_admin());
    }
    let id = cookie(headers, DEVICE_COOKIE)
        .ok_or_else(to_admin)?
        .to_string();
    let link = app.link(&id);
    if !link.online() {
        return Err(Redirect::to(&format!("/admin?open={id}")));
    }
    Ok((id, link))
}

/// A read: from the cache, or one request to the device shared by every
/// browser asking for the same path meanwhile.
async fn get(link: Arc<Link>, path: String, id: &str) -> Response {
    let cached = link
        .cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .fresh(&path);
    if let Some(answer) = cached {
        return answer_to_response(answer);
    }
    let flight = join_flight(&link, &path);
    let _guard = WaiterGuard(Arc::clone(&flight.waiters));
    let mut rx = flight.rx.clone();
    loop {
        if let Some(outcome) = rx.borrow().clone() {
            return outcome_to_response(outcome, id);
        }
        if rx.changed().await.is_err() {
            return outcome_to_response(RelayOutcome::Timeout, id);
        }
    }
}

/// Counts one more waiter, unless nobody waits any more.
fn join(waiters: &AtomicUsize) -> bool {
    let mut now = waiters.load(Ordering::SeqCst);
    while now > 0 {
        match waiters.compare_exchange_weak(now, now + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(changed) => now = changed,
        }
    }
    false
}

/// The request in flight for `path`, started if there is none; counts this
/// browser among its waiters. One nobody waits for any more is not joined:
/// the device may have skipped it already.
fn join_flight(link: &Arc<Link>, path: &str) -> Arc<Flight> {
    let mut flights = link.flights.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(flight) = flights.get(path) {
        if join(&flight.waiters) {
            return flight.clone();
        }
    }
    let (tx, rx) = watch::channel(None);
    let flight = Arc::new(Flight {
        rid: random_hex(8),
        generation: link
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .generation,
        tx,
        rx,
        waiters: Arc::new(AtomicUsize::new(1)),
    });
    flights.insert(path.to_string(), flight.clone());
    tokio::spawn(run_flight(
        Arc::clone(link),
        path.to_string(),
        Arc::clone(&flight),
    ));
    flight
}

/// A change: always its own request, and the cache is dropped after it.
async fn post(link: Arc<Link>, path: String, id: &str, request: Request) -> Response {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let Ok(body) = to_bytes(request.into_body(), remote::MAX_BODY).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "Завеликий запит.").into_response();
    };
    outcome_to_response(change(&link, path, content_type, body).await, id)
}

/// Hands the panel a change and waits for its answer.
pub(crate) async fn change(
    link: &Link,
    path: String,
    content_type: Option<String>,
    body: Bytes,
) -> RelayOutcome {
    let waiters = Arc::new(AtomicUsize::new(1));
    let _guard = WaiterGuard(Arc::clone(&waiters));
    let job = TunnelRequest {
        rid: random_hex(8),
        method: remote::Method::Post,
        path,
        cookie: None,
        content_type,
        body_len: body.len(),
    };
    let outcome = ask(link, job, body, waiters).await;
    // After any POST, drop that device's cache so the next read is fresh.
    link.drop_cache();
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_ends_at_the_first_blank_line() {
        assert_eq!(
            split_head(b"status: 200\n\nbody"),
            Some(("status: 200\n".to_string(), 13))
        );
        assert_eq!(split_head(b"\nbody"), Some((String::new(), 1)));
        assert_eq!(split_head(b"status: 200\nbody"), None);
    }
}
