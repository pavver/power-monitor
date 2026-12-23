//! A device's journal: the notes its check-ins carried (why it started, how
//! it last crashed), each with when it first and last came.

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::PoisonError;

use crate::admin::{login_first, unknown_device};
use crate::App;

/// The notes kept per device; the oldest go first.
const KEEP: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Note {
    pub text: String,
    /// Unix seconds of the first check-in that carried it.
    pub first: u64,
    /// Unix seconds of the last one.
    pub last: u64,
}

/// A check-in's note at `now`. The same note as the last one moves that
/// one's `last`; another note is a new entry. No note: nothing. A device
/// tells its starts apart within the note (firmware: its run's number), so
/// neither a retried check-in nor remote support switched on again makes
/// a start that never happened.
pub(crate) fn record(notes: &mut Vec<Note>, text: &str, now: u64) {
    if text.is_empty() {
        return;
    }
    match notes.last_mut() {
        Some(last) if last.text == text => last.last = now,
        _ => {
            notes.push(Note {
                text: text.to_string(),
                first: now,
                last: now,
            });
            let extra = notes.len().saturating_sub(KEEP);
            notes.drain(..extra);
        }
    }
}

pub(crate) fn routes(router: Router<App>) -> Router<App> {
    router.route("/admin/api/devices/{id}/journal", get(show))
}

/// The device's journal, newest first.
async fn show(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !app.is_admin(&headers) {
        return login_first();
    }
    let notes: Vec<Note> = match app
        .0
        .devices
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
    {
        Some(device) => device.notes.iter().rev().cloned().collect(),
        None => return unknown_device(),
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(notes)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str, first: u64, last: u64) -> Note {
        Note {
            text: text.to_string(),
            first,
            last,
        }
    }

    #[test]
    fn the_same_note_again_moves_only_its_last_time() {
        let mut notes = Vec::new();
        record(&mut notes, "запуск 1a2b: PowerOn", 100);
        record(&mut notes, "запуск 1a2b: PowerOn", 3_700);
        record(&mut notes, "запуск 1a2b: PowerOn", 7_300);
        assert_eq!(notes, [note("запуск 1a2b: PowerOn", 100, 7_300)]);
    }

    #[test]
    fn another_note_is_a_new_entry() {
        let mut notes = Vec::new();
        record(&mut notes, "запуск 1a2b: PowerOn", 100);
        record(&mut notes, "запуск 3c4d: Software", 200);
        record(&mut notes, "запуск 5e6f: Software", 300);
        assert_eq!(
            notes,
            [
                note("запуск 1a2b: PowerOn", 100, 100),
                note("запуск 3c4d: Software", 200, 200),
                note("запуск 5e6f: Software", 300, 300),
            ]
        );
    }

    #[test]
    fn a_check_in_without_a_note_leaves_the_journal_alone() {
        let mut notes = vec![note("запуск 1a2b: PowerOn", 100, 100)];
        record(&mut notes, "", 200);
        assert_eq!(notes, [note("запуск 1a2b: PowerOn", 100, 100)]);
    }

    #[test]
    fn only_the_newest_notes_are_kept() {
        let mut notes = Vec::new();
        for at in 0..KEEP as u64 + 5 {
            record(&mut notes, &format!("запуск {at}"), at);
        }
        assert_eq!(notes.len(), KEEP);
        assert_eq!(notes[0].first, 5);
        assert_eq!(notes[KEEP - 1].text, format!("запуск {}", KEEP + 4));
    }
}
