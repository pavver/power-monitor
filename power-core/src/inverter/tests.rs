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
