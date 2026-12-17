use super::three::*;
use crate::inverter::{Counters, Reading};

/// Each block as the inverter would answer it, from `(address, value)`;
/// every other register zero.
fn answered(values: &[(u16, u16)]) -> Vec<Vec<u16>> {
    answered_to(&BLOCKS, values)
}

fn answered_to(blocks: &[(u16, u16)], values: &[(u16, u16)]) -> Vec<Vec<u16>> {
    blocks
        .iter()
        .map(|&(start, count)| {
            (start..start + count)
                .map(|address| {
                    values
                        .iter()
                        .find(|(a, _)| *a == address)
                        .map_or(0, |(_, v)| *v)
                })
                .collect()
        })
        .collect()
}

/// Signed registers as the inverter sends them.
fn s16(value: i16) -> u16 {
    value as u16
}

/// A summer noon in a 3-phase house: two strings, selling, charging.
fn noon() -> Vec<Vec<u16>> {
    answered(&[
        (500, 2),
        (514, 52),
        (515, 31),
        (516, 0x2345),
        (517, 0x0001),
        (518, 41_000),
        (520, 12),
        (521, 7),
        (522, 9_000),
        (524, 650),
        (527, 70_00),
        (528, 0x0002),
        (534, 0xFFFF),
        (535, 0x0000),
        (541, 1_000 + 423),
        (587, 5_316),
        (588, 87),
        (590, s16(-1_850)),
        (591, s16(-3_480)),
        (598, 2_301),
        (599, 2_288),
        (600, 2_315),
        (622, s16(-310)),
        (623, s16(-305)),
        (624, s16(-298)),
        (625, s16(-913)),
        (653, 1_420),
        (672, 2_540),
        (673, 1_660),
    ])
}

#[test]
fn a_reading_takes_each_flow_from_the_houses_side() {
    let reading = reading(&noon()).unwrap();
    assert_eq!(
        reading,
        Reading {
            solar_w: 4_200,
            grid_w: -913,
            load_w: 1_420,
            battery_w: -1_850,
            battery_soc: Some(87),
            battery_mv: Some(53_160),
            battery_ma: Some(-34_800),
            grid_phase_dv: vec![2_301, 2_288, 2_315],
            grid_phase_w: vec![-310, -305, -298],
            temperature_dc: Some(423),
            counters: Some(Counters {
                solar_wh: 0xFFFF * 100,
                bought_wh: 9_000 * 100,
                sold_wh: 650 * 100,
                charged_wh: (0x1_2345) * 100,
                discharged_wh: 41_000 * 100,
                load_wh: (0x2_0000 + 7_000) * 100,
            }),
        }
    );
}

#[test]
fn every_string_counts_in_the_solar_power() {
    let mut blocks = noon();
    let strings = BLOCKS
        .iter()
        .position(|&(s, c)| (s..s + c).contains(&675))
        .unwrap();
    let start = BLOCKS[strings].0;
    blocks[strings][usize::from(674 - start)] = 100;
    blocks[strings][usize::from(675 - start)] = 10;
    assert_eq!(reading(&blocks).unwrap().solar_w, 4_310);
}

#[test]
fn a_missing_or_short_block_gives_no_reading() {
    let mut blocks = noon();
    blocks.pop();
    assert_eq!(reading(&blocks), None);
    let mut blocks = noon();
    blocks[1].pop();
    assert_eq!(reading(&blocks), None);
}

#[test]
fn the_blocks_are_requests_a_deye_answers() {
    for (start, count) in BLOCKS {
        assert!((1..=60).contains(&count), "{start}: {count}");
    }
}

/// A battery the inverter does not know (or a lead-acid one set by
/// voltage) can say a charge past 100: only that is dropped.
#[test]
fn a_charge_past_full_is_left_out_alone() {
    for soc in [101, 300] {
        let mut blocks = noon();
        blocks[1][588 - 586] = soc;
        let reading = reading(&blocks).unwrap();
        assert_eq!(reading.battery_soc, None);
        assert_eq!(reading.grid_w, -913);
    }
    let mut blocks = noon();
    blocks[1][588 - 586] = 100;
    assert_eq!(reading(&blocks).unwrap().battery_soc, Some(100));
}

mod one_phase {
    use super::{answered_to, s16};
    use crate::deye::one::*;
    use crate::inverter::{Counters, Reading};

    /// An evening on a single-phase Deye: the battery feeds the house,
    /// the panels nearly done, a little bought.
    fn evening() -> Vec<Vec<u16>> {
        answered_to(
            &BLOCKS,
            &[
                (70, 61),
                (72, 0x1234),
                (73, 0x0002),
                (74, 51_000),
                (78, 9_000),
                (79, 5_000),
                (80, 0x0001),
                (81, 650),
                (85, 7_000),
                (90, 1_385),
                (96, 30_000),
                (97, 0x0003),
                (150, 2_288),
                (169, 120),
                (178, 1_640),
                (183, 5_120),
                (184, 63),
                (186, 210),
                (187, 95),
                (190, s16(1_330)),
                (191, s16(2_598)),
            ],
        )
    }

    #[test]
    fn a_reading_takes_each_flow_from_the_house_s_side() {
        assert_eq!(
            reading(&evening()),
            Some(Reading {
                solar_w: 305,
                grid_w: 120,
                load_w: 1_640,
                battery_w: 1_330,
                battery_soc: Some(63),
                battery_mv: Some(51_200),
                battery_ma: Some(25_980),
                grid_phase_dv: vec![2_288],
                grid_phase_w: vec![120],
                temperature_dc: Some(385),
                counters: Some(Counters {
                    solar_wh: (3 << 16 | 30_000) * 100,
                    // Low word at 78, high at 80: 79 is the grid's frequency.
                    bought_wh: (1 << 16 | 9_000) * 100,
                    sold_wh: 650 * 100,
                    charged_wh: (2 << 16 | 0x1234) * 100,
                    discharged_wh: 51_000 * 100,
                    load_wh: 7_000 * 100,
                }),
            })
        );
    }

    #[test]
    fn a_missing_or_short_block_gives_no_reading() {
        let mut blocks = evening();
        blocks[1].pop();
        assert_eq!(reading(&blocks), None);
        assert_eq!(reading(&evening()[..1]), None);
    }

    #[test]
    fn the_blocks_are_requests_a_deye_answers() {
        for (start, count) in BLOCKS {
            assert!((1..=125).contains(&count), "{start}: {count}");
        }
    }
}
