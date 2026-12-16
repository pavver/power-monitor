use super::*;
use crate::inverter::Reading;

/// Each block as the inverter would answer it, from `(address, value)`;
/// every other register zero.
fn answered(blocks: &[(u16, u16)], values: &[(u16, u16)]) -> Vec<Vec<u16>> {
    blocks
        .iter()
        .map(|&(start, count)| {
            (start..start + count)
                .map(|a| values.iter().find(|(v, _)| *v == a).map_or(0, |(_, w)| *w))
                .collect()
        })
        .collect()
}

fn s16(value: i16) -> u16 {
    value as u16
}

/// A sunny morning on the 6.2 kW: panels charge the battery, the grid
/// tops up the house.
#[test]
fn the_6k_reads_its_one_block() {
    let blocks = answered(
        &six::BLOCKS,
        &[
            (202, 2_312),
            (204, 350),
            (213, 1_150),
            (215, 528),
            (223, 2_480),
            (227, 41),
            (229, 64),
            (232, s16(305)),
        ],
    );
    assert_eq!(
        six::reading(&blocks),
        Some(Reading {
            solar_w: 2_480,
            grid_w: 350,
            load_w: 1_150,
            battery_w: -1_610,
            battery_soc: Some(64),
            battery_mv: Some(52_800),
            battery_ma: Some(-30_500),
            grid_phase_dv: vec![2_312],
            grid_phase_w: vec![350],
            temperature_dc: Some(410),
            counters: None,
        })
    );
}

/// An evening on the 11 kW: two strings nearly done, the battery feeds
/// the house and some goes back to the grid.
#[test]
fn the_11k_reads_its_small_blocks() {
    let blocks = answered(
        &eleven::BLOCKS,
        &[
            (231, 38),
            (277, 515),
            (278, s16(-412)),
            (280, 71),
            (338, 2_290),
            (340, s16(-120)),
            (348, 2_010),
            (353, 300),
            (391, 95),
        ],
    );
    assert_eq!(
        eleven::reading(&blocks),
        Some(Reading {
            solar_w: 395,
            grid_w: -120,
            load_w: 2_010,
            battery_w: 2_121,
            battery_soc: Some(71),
            battery_mv: Some(51_500),
            battery_ma: Some(41_200),
            grid_phase_dv: vec![2_290],
            grid_phase_w: vec![-120],
            temperature_dc: Some(380),
            counters: None,
        })
    );
}

#[test]
fn a_missing_block_gives_no_reading() {
    let mut blocks = answered(&six::BLOCKS, &[]);
    blocks[0].truncate(20);
    assert_eq!(six::reading(&blocks), None);
    let mut blocks = answered(&eleven::BLOCKS, &[]);
    blocks.pop();
    assert_eq!(eleven::reading(&blocks), None);
}

#[test]
fn a_charge_past_full_is_left_out() {
    let blocks = answered(&six::BLOCKS, &[(229, 101)]);
    assert_eq!(six::reading(&blocks).unwrap().battery_soc, None);
    let blocks = answered(&eleven::BLOCKS, &[(280, 100)]);
    assert_eq!(eleven::reading(&blocks).unwrap().battery_soc, Some(100));
}

/// Panels at night: some firmware sends a small negative PV power.
#[test]
fn solar_is_never_below_zero() {
    let blocks = answered(&six::BLOCKS, &[(223, s16(-3))]);
    assert_eq!(six::reading(&blocks).unwrap().solar_w, 0);
}

#[test]
fn every_request_is_one_the_inverters_answer() {
    for (start, count) in six::BLOCKS.into_iter().chain(eleven::BLOCKS) {
        assert!((1..=44).contains(&count), "{start}: {count}");
    }
}
