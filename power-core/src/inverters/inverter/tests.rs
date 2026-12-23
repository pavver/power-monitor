use super::*;

fn counters(base: u64) -> Counters {
    Counters {
        solar_wh: base + 6,
        bought_wh: base + 5,
        sold_wh: base + 4,
        charged_wh: base + 3,
        discharged_wh: base + 2,
        load_wh: base + 1,
    }
}

#[test]
fn energy_between_two_readings_is_their_difference() {
    let later = Counters {
        solar_wh: 12_306,
        bought_wh: 1_005,
        sold_wh: 4,
        charged_wh: 5_003,
        discharged_wh: 2_402,
        load_wh: 8_001,
    };
    assert_eq!(
        later.since(&counters(0)),
        Some(Counters {
            solar_wh: 12_300,
            bought_wh: 1_000,
            sold_wh: 0,
            charged_wh: 5_000,
            discharged_wh: 2_400,
            load_wh: 8_000,
        })
    );
}

/// An inverter replaced or reset starts its counters again: that span has
/// no honest energy.
#[test]
fn a_counter_that_went_back_gives_no_energy() {
    let earlier = counters(1_000);
    for field in 0..6 {
        let mut later = counters(2_000);
        let back = [
            &mut later.solar_wh,
            &mut later.bought_wh,
            &mut later.sold_wh,
            &mut later.charged_wh,
            &mut later.discharged_wh,
            &mut later.load_wh,
        ];
        *back.into_iter().nth(field).unwrap() = 0;
        assert_eq!(later.since(&earlier), None, "field {field}");
    }
    assert!(counters(1_000).since(&earlier).is_some());
}

fn flows(solar_w: u32, grid_w: i32, load_w: i32, battery_w: i32) -> Reading {
    Reading {
        solar_w,
        grid_w,
        load_w,
        battery_w,
        battery_soc: None,
        battery_mv: None,
        battery_ma: None,
        grid_phase_dv: vec![],
        grid_phase_w: vec![],
        temperature_dc: None,
        counters: None,
    }
}

const HOUR_MS: u64 = 3_600_000;

/// `reading` held for `ms`, read every 10 s.
fn hold(meter: &mut Meter, reading: &Reading, ms: u64) {
    for _ in 0..ms / 10_000 {
        meter.add(reading, 10_000);
    }
}

#[test]
fn an_hour_of_flows_counts_each_way() {
    let mut meter = Meter::default();
    hold(&mut meter, &flows(1_000, 500, 1_200, -300), HOUR_MS);
    hold(&mut meter, &flows(0, -200, 800, 1_000), HOUR_MS / 2);
    assert_eq!(
        meter.counters(),
        Counters {
            solar_wh: 1_000,
            bought_wh: 500,
            sold_wh: 100,
            charged_wh: 300,
            discharged_wh: 500,
            load_wh: 1_600,
        }
    );
}

/// Ten seconds at a time, as the inverter is read: nothing is lost to
/// rounding however small each step.
#[test]
fn small_steps_add_up_without_rounding_away() {
    let mut meter = Meter::default();
    for _ in 0..360 {
        meter.add(&flows(37, 0, 0, 0), 10_000);
    }
    assert_eq!(meter.counters().solar_wh, 37);
}

/// A reading missed for longer than this says nothing of the time
/// between: better no energy than a guess.
#[test]
fn a_long_gap_counts_nothing() {
    let mut meter = Meter::default();
    meter.add(&flows(5_000, 0, 0, 0), GAP_MS + 1);
    assert_eq!(meter.counters().solar_wh, 0);
    meter.add(&flows(3_600, 0, 0, 0), GAP_MS);
    assert_eq!(meter.counters().solar_wh, 3_600 * GAP_MS / HOUR_MS);
}

#[test]
fn a_meter_goes_on_from_saved_counters() {
    let mut meter = Meter::from(counters(1_000));
    hold(&mut meter, &flows(3_600, 0, 0, 0), HOUR_MS);
    assert_eq!(meter.counters().solar_wh, 1_006 + 3_600);
    assert_eq!(meter.counters().load_wh, 1_001);
}

#[test]
fn counters_are_kept_as_text_and_read_back() {
    let kept = counters(1_000);
    assert_eq!(Counters::parse(&kept.to_text()), Some(kept));
    assert_eq!(Counters::parse("1,2,3,4,5"), None, "one short");
    assert_eq!(Counters::parse("1,2,3,4,5,6,7"), None, "one over");
    assert_eq!(Counters::parse("1,2,3,x,5,6"), None);
}
