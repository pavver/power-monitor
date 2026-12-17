//! The inverter's energy by local day: the counters at the day's start,
//! and the day before's energy for the report sent when a new day begins.
//! Only a day watched from its start to its end is reported.

use crate::clock::Local;
use crate::form;
use crate::inverter::Counters;

/// A day's first reading after this minute (00:10) comes too late to
/// tell where the day before ended: neither is whole.
pub const LATE_MINUTE: u8 = 10;

/// The day under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    /// Its first reading.
    pub began: Local,
    pub start: Counters,
    /// Begun on time right after a day watched to its end.
    pub whole: bool,
}

/// The day before, watched whole: its date and energy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Finished {
    pub date: Local,
    pub energy: Counters,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Days {
    pub today: Option<Day>,
    pub yesterday: Option<Finished>,
}

impl Days {
    /// Takes a reading's counters at local time `now`; whether anything
    /// changed (a new day began), so it is kept.
    pub fn take(&mut self, counters: Counters, now: Local) -> bool {
        let on_time =
            |day: &Day| now.days == day.began.days + 1 && now.hour == 0 && now.minute < LATE_MINUTE;
        let whole = match &self.today {
            Some(day) if day.began.days == now.days => return false,
            Some(day) => {
                let whole = on_time(day);
                self.yesterday = (day.whole && whole)
                    .then(|| counters.since(&day.start))
                    .flatten()
                    .map(|energy| Finished {
                        date: day.began,
                        energy,
                    });
                whole
            }
            None => false,
        };
        self.today = Some(Day {
            began: now,
            start: counters,
            whole,
        });
        true
    }

    /// The energy since the day began.
    pub fn today_so_far(&self, counters: &Counters) -> Option<Counters> {
        counters.since(&self.today?.start)
    }

    pub fn to_form(&self) -> String {
        let today = self.today.map(|day| {
            format!(
                "{},{},{}",
                moment(&day.began),
                u8::from(day.whole),
                day.start.to_text()
            )
        });
        let yesterday = self
            .yesterday
            .map(|done| format!("{},{}", moment(&done.date), done.energy.to_text()));
        form::encode(&[
            ("today", &today.unwrap_or_default()),
            ("yesterday", &yesterday.unwrap_or_default()),
        ])
    }

    pub fn from_form(body: &str) -> Option<Self> {
        let fields = form::parse(body);
        Some(Self {
            today: optional(form::field(&fields, "today"), parse_day)?,
            yesterday: optional(form::field(&fields, "yesterday"), parse_finished)?,
        })
    }
}

/// "2026-12-16 00:01,1,<counters>".
fn parse_day(text: &str) -> Option<Day> {
    let mut parts = text.splitn(3, ',');
    let began = parse_moment(parts.next()?)?;
    let whole = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let start = Counters::parse(parts.next()?)?;
    Some(Day {
        began,
        start,
        whole,
    })
}

/// "2026-12-16 00:01,<counters>".
fn parse_finished(text: &str) -> Option<Finished> {
    let (date, energy) = text.split_once(',')?;
    Some(Finished {
        date: parse_moment(date)?,
        energy: Counters::parse(energy)?,
    })
}

/// Empty is `None`; anything else must parse.
fn optional<T>(text: &str, parse: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
    if text.is_empty() {
        Some(None)
    } else {
        parse(text).map(Some)
    }
}

fn moment(at: &Local) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        at.year, at.month, at.day, at.hour, at.minute
    )
}

fn parse_moment(text: &str) -> Option<Local> {
    let (date, time) = text.split_once(' ')?;
    let (year, month, day) = parse_date(date)?;
    let (hour, minute) = time.split_once(':')?;
    Some(Local::new(
        year,
        month,
        day,
        hour.parse().ok()?,
        minute.parse().ok()?,
    ))
}

/// "2026-12-16".
fn parse_date(text: &str) -> Option<(i32, u8, u8)> {
    let mut parts = text.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((year, month, day))
}

#[cfg(test)]
mod tests;
