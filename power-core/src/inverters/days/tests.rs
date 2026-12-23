use super::*;
use crate::clock::Local;

fn wh(solar: u64) -> Counters {
    Counters {
        solar_wh: solar,
        bought_wh: solar / 2,
        sold_wh: solar / 4,
        charged_wh: solar / 5,
        discharged_wh: solar / 10,
        load_wh: solar * 2,
    }
}

fn at(day: u8, hour: u8, minute: u8) -> Local {
    Local::new(2026, 12, day, hour, minute)
}

/// Watched from midnight to midnight.
fn watched_day() -> Days {
    let mut days = Days::default();
    days.take(wh(1_000), at(15, 23, 59));
    days.take(wh(1_100), at(16, 0, 0));
    days
}

#[test]
fn a_day_watched_whole_is_reported_when_the_next_begins() {
    let mut days = watched_day();
    assert_eq!(
        days.yesterday, None,
        "the 15th was not watched from its start"
    );
    assert!(!days.take(wh(19_000), at(16, 23, 59)), "the same day");
    assert!(days.take(wh(19_200), at(17, 0, 0)));
    assert_eq!(
        days.yesterday,
        Some(Finished {
            date: at(16, 0, 0),
            energy: wh(18_100),
        })
    );
    assert!(days.take(wh(40_000), at(18, 0, 1)));
    assert_eq!(days.yesterday.unwrap().energy, wh(20_800), "and so on");
}

#[test]
fn a_day_begun_late_is_not_whole() {
    let mut days = Days::default();
    days.take(wh(1_000), at(16, 14, 5));
    assert!(!days.today.unwrap().whole);
    assert_eq!(Days::from_form(&days.to_form()), Some(days), "kept as such");
    days.take(wh(5_000), at(17, 0, 0));
    assert_eq!(days.yesterday, None, "from 14:05 only");
}

/// Off at midnight: the new day's first reading came late, so what it
/// holds since the day before's start is not that day's alone.
#[test]
fn a_day_rolled_late_is_not_reported_nor_the_one_it_begins() {
    let mut days = watched_day();
    days.take(wh(19_200), at(17, 7, 30));
    assert_eq!(days.yesterday, None);
    days.take(wh(30_000), at(18, 0, 0));
    assert_eq!(days.yesterday, None, "the 17th from 07:30 only");
}

#[test]
fn a_day_rolled_within_its_first_minutes_is_whole() {
    let mut days = watched_day();
    days.take(wh(19_200), at(17, 0, LATE_MINUTE - 1));
    assert!(days.yesterday.is_some());
    let mut days = watched_day();
    days.take(wh(19_200), at(17, 0, LATE_MINUTE));
    assert_eq!(days.yesterday, None);
}

#[test]
fn a_skipped_day_is_not_reported() {
    let mut days = watched_day();
    days.take(wh(30_000), at(18, 0, 0));
    assert_eq!(days.yesterday, None, "the 16th and the 17th together");
}

/// A meter that started again from zero cannot tell the day's energy.
#[test]
fn counters_that_went_back_report_nothing() {
    let mut days = watched_day();
    days.take(wh(50), at(17, 0, 0));
    assert_eq!(days.yesterday, None);
}

#[test]
fn days_are_kept_as_text_and_read_back() {
    let mut days = watched_day();
    days.take(wh(19_200), at(17, 0, 0));
    assert_eq!(Days::from_form(&days.to_form()), Some(days));
    let fresh = Days::default();
    assert_eq!(Days::from_form(&fresh.to_form()), Some(fresh));
    assert_eq!(Days::from_form("today=junk"), None);
}

#[test]
fn energy_since_midnight() {
    let days = watched_day();
    assert_eq!(days.today_so_far(&wh(1_600)), Some(wh(500)));
    assert_eq!(Days::default().today_so_far(&wh(1_600)), None);
}
