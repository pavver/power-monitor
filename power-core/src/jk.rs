//! JK BMS over Bluetooth LE, read-only (protocol "JK02", byte layout as
//! decoded by esphome-jk-bms). The BMS answers on one characteristic with
//! 300-byte frames split into notifications; a frame is
//! `55 AA EB 90 <type> <counter> <payload…> <sum of the first 299 bytes>`.

use serde::Serialize;

/// GATT service and characteristic the BMS talks through.
pub const SERVICE: u16 = 0xFFE0;
pub const CHARACTERISTIC: u16 = 0xFFE1;

const FRAME_LEN: usize = 300;
const HEADER: [u8; 4] = [0x55, 0xAA, 0xEB, 0x90];
/// Longer than any frame: something got lost, start over.
const MAX_BUFFER: usize = 400;

/// A Bluetooth device heard while looking for the BMS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub name: String,
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    pub random: bool,
    pub rssi: i8,
    /// Advertises the BMS service.
    pub service: bool,
}

impl Found {
    /// Looks like a JK BMS: offers its service or carries its name.
    pub fn likely(&self) -> bool {
        self.service
            || self
                .name
                .get(..2)
                .is_some_and(|start| start.eq_ignore_ascii_case("jk"))
    }
}

/// The list the page shows: named devices once each (strongest signal),
/// likely BMS first, then by signal.
pub fn candidates(mut found: Vec<Found>) -> Vec<Found> {
    found.retain(|f| !f.name.is_empty());
    found.sort_by_key(|f| (!f.likely(), std::cmp::Reverse(f.rssi)));
    crate::api::first_of_each(&mut found, |f| f.address.clone());
    found
}

/// What to ask the BMS for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Model and versions; answered once with a device info frame.
    DeviceInfo,
    /// Measurements; the BMS then keeps sending cell info frames about once a second.
    CellInfo,
}

/// The 20-byte command for `request`.
pub fn command(request: Request) -> [u8; 20] {
    let mut frame = [0; 20];
    frame[..4].copy_from_slice(&[0xAA, 0x55, 0x90, 0xEB]);
    frame[4] = match request {
        Request::DeviceInfo => 0x97,
        Request::CellInfo => 0x96,
    };
    frame[19] = sum(&frame[..19]);
    frame
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |acc, &b| acc.wrapping_add(b))
}

/// Glues notifications into whole frames.
#[derive(Debug, Default)]
pub struct Assembler {
    buffer: Vec<u8>,
}

/// A frame whose checksum matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    DeviceInfo(DeviceInfo),
    /// Measurements; how to read them depends on the device's layout.
    CellInfo(Vec<u8>),
    Other(u8),
}

impl Assembler {
    /// Adds one notification; returns the frame it completes, if any.
    pub fn push(&mut self, chunk: &[u8]) -> Option<Frame> {
        if chunk.starts_with(&HEADER) || self.buffer.len() + chunk.len() > MAX_BUFFER {
            self.buffer.clear();
        }
        self.buffer.extend_from_slice(chunk);
        if self.buffer.len() < FRAME_LEN {
            return None;
        }
        // Some units send 320 bytes; the checksum still closes byte 300.
        let frame: Vec<u8> = self.buffer.drain(..).take(FRAME_LEN).collect();
        if !frame.starts_with(&HEADER) || sum(&frame[..FRAME_LEN - 1]) != frame[FRAME_LEN - 1] {
            return None;
        }
        Some(match frame[4] {
            0x02 => Frame::CellInfo(frame),
            0x03 => Frame::DeviceInfo(DeviceInfo {
                model: text(&frame[6..22]),
                hardware: text(&frame[22..30]),
                software: text(&frame[30..38]),
            }),
            kind => Frame::Other(kind),
        })
    }
}

/// Model and versions from the device info frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub model: String,
    pub hardware: String,
    pub software: String,
}

/// Where the cell info fields sit: hardware 11 and later report up to 32
/// cells, which moves everything after the cell list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Cells24,
    Cells32,
}

impl DeviceInfo {
    pub fn layout(&self) -> Layout {
        let major: String = self
            .hardware
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        match major.parse::<u32>() {
            Ok(major) if major >= 11 => Layout::Cells32,
            _ => Layout::Cells24,
        }
    }
}

/// What the page and the messages show of a cell info frame, in the units
/// the BMS sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reading {
    pub voltage_mv: u32,
    pub soc: u8,
    pub remaining_mah: u32,
    /// What the battery holds when full.
    pub capacity_mah: u32,
    pub current_ma: i32,
    pub power_mw: i32,
}

/// Template variables for a reading, in the order the page lists them.
pub const VARIABLES: [&str; 5] = [
    "battery_soc",
    "bms_voltage",
    "bms_energy",
    "bms_current",
    "bms_power",
];

/// Below this power, either way, the battery idles: its current is the
/// BMS's own and noise, too small for a forecast or for a line of its own.
const IDLE_MW: u32 = 20_000;

impl Reading {
    /// How long what is left lasts at the current draw; `None` unless the
    /// battery is discharging.
    pub fn runtime_ms(&self) -> Option<u64> {
        (!self.is_idle() && self.current_ma < 0).then(|| self.ms_at_current(self.remaining_mah))
    }

    /// How long until full at the current charge; `None` unless the battery
    /// is charging and not full yet.
    pub fn charge_time_ms(&self) -> Option<u64> {
        let missing_mah = self.capacity_mah.saturating_sub(self.remaining_mah);
        (!self.is_idle() && self.current_ma > 0 && missing_mah > 0)
            .then(|| self.ms_at_current(missing_mah))
    }

    /// Under 20 W either way: neither charging nor discharging to speak of.
    pub fn is_idle(&self) -> bool {
        self.power_mw.unsigned_abs() < IDLE_MW
    }

    /// Milliseconds `mah` takes at the present current, either way.
    fn ms_at_current(&self, mah: u32) -> u64 {
        u64::from(mah) * 3_600_000 / u64::from(self.current_ma.unsigned_abs())
    }

    /// Each of `VARIABLES` with its value as people read it, without units:
    /// percent, volts, the energy left in kilowatt-hours, amperes, and watts.
    pub fn values(&self) -> [(&'static str, String); 5] {
        let volts = f64::from(self.voltage_mv) / 1e3;
        let kwh = f64::from(self.remaining_mah) * f64::from(self.voltage_mv) / 1e9;
        let amperes = f64::from(self.current_ma) / 1e3;
        let watts = (f64::from(self.power_mw) / 1e3).round() as i32;
        let current_str = match format!("{amperes:.1}") {
            s if s == "-0.0" => "0.0".to_string(),
            s => s,
        };
        let [soc, voltage, energy, current, power] = VARIABLES;
        [
            (soc, self.soc.to_string()),
            (voltage, format!("{volts:.2}")),
            (energy, format!("{kwh:.2}")),
            (current, current_str),
            (power, watts.to_string()),
        ]
    }
}

/// Reads a cell info frame laid out as `layout`.
pub fn reading(frame: &[u8], layout: Layout) -> Reading {
    // Hardware 11 lists 32 cells instead of 24, moving every later field.
    let shift = match layout {
        Layout::Cells24 => 0,
        Layout::Cells32 => 32,
    };
    let at = |i: usize| i + shift;
    let u32_at =
        |i: usize| u32::from_le_bytes([frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]);
    let i32_at =
        |i: usize| i32::from_le_bytes([frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]);
    let current_ma = i32_at(at(126));
    let power = (u32_at(at(122)) as i32).abs();
    let power_mw = if current_ma < 0 { -power } else { power };
    Reading {
        voltage_mv: u32_at(at(118)),
        soc: frame[at(141)],
        remaining_mah: u32_at(at(142)),
        capacity_mah: u32_at(at(146)),
        current_ma,
        power_mw,
    }
}

/// A zero-padded ASCII field.
fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jk_frames::*;

    /// Feeds `frame` the way BLE delivers it: 20-byte notifications.
    fn receive(frame: &[u8]) -> Option<Frame> {
        let mut assembler = Assembler::default();
        let mut result = None;
        for chunk in frame.chunks(20) {
            result = assembler.push(chunk).or(result);
        }
        result
    }

    fn device(frame: &[u8]) -> DeviceInfo {
        match receive(frame) {
            Some(Frame::DeviceInfo(info)) => info,
            other => panic!("not a device info frame: {other:?}"),
        }
    }

    fn measured(device_frame: &[u8], cells_frame: &[u8]) -> Reading {
        let layout = device(device_frame).layout();
        match receive(cells_frame) {
            Some(Frame::CellInfo(bytes)) => reading(&bytes, layout),
            other => panic!("not a cell info frame: {other:?}"),
        }
    }

    #[test]
    fn commands_are_framed_and_summed() {
        let device = command(Request::DeviceInfo);
        assert_eq!(device[..6], [0xAA, 0x55, 0x90, 0xEB, 0x97, 0x00]);
        assert!(device[6..19].iter().all(|&b| b == 0));
        assert_eq!(device[19], 0x11); // (0xAA + 0x55 + 0x90 + 0xEB + 0x97) mod 256
        assert_eq!(command(Request::CellInfo)[4], 0x96);
        assert_eq!(command(Request::CellInfo)[19], 0x10);
    }

    #[test]
    fn device_info_names_model_and_versions() {
        assert_eq!(
            device(&DEVICE_INFO_JK02_24S_V10),
            DeviceInfo {
                model: "JK-B2A24S20P".into(),
                hardware: "10.XG".into(),
                software: "10.07".into()
            }
        );
        assert_eq!(device(&DEVICE_INFO_JK02_32S_V15).hardware, "15A");
    }

    #[test]
    fn hardware_from_11_on_uses_the_32_cell_layout() {
        assert_eq!(device(&DEVICE_INFO_JK02_24S_V10).layout(), Layout::Cells24);
        assert_eq!(device(&DEVICE_INFO_JK02_32S_V11).layout(), Layout::Cells32);
        assert_eq!(device(&DEVICE_INFO_JK02_32S_V15).layout(), Layout::Cells32);
    }

    #[test]
    fn reads_a_24_cell_unit() {
        let r = measured(&DEVICE_INFO_JK02_24S_V10, &CELL_INFO_JK02_24S_V10);
        assert_eq!(
            r,
            Reading {
                voltage_mv: 78_735,
                soc: 85,
                remaining_mah: 42_804,
                capacity_mah: 50_000,
                current_ma: 0,
                power_mw: 0
            }
        );
    }

    #[test]
    fn reads_a_32_cell_unit() {
        assert_eq!(
            measured(&DEVICE_INFO_JK02_32S_V11, &CELL_INFO_JK02_32S_V11),
            Reading {
                voltage_mv: 51_689,
                soc: 52,
                remaining_mah: 1_043,
                capacity_mah: 2_000,
                current_ma: 0,
                power_mw: 0
            }
        );
        assert_eq!(
            measured(&DEVICE_INFO_JK02_32S_V15, &CELL_INFO_JK02_32S_V15),
            Reading {
                voltage_mv: 53_224,
                soc: 25,
                remaining_mah: 49_286,
                capacity_mah: 200_000,
                current_ma: 31_881,
                power_mw: 1_696_842,
            }
        );
    }

    #[test]
    fn values_read_like_a_dashboard() {
        let r = measured(&DEVICE_INFO_JK02_32S_V15, &CELL_INFO_JK02_32S_V15);
        // 49.286 Ah at 53.224 V is 2.623 kWh; 31.881 A at 53.224 V is 1697 W.
        assert_eq!(
            r.values(),
            [
                ("battery_soc", "25".into()),
                ("bms_voltage", "53.22".into()),
                ("bms_energy", "2.62".into()),
                ("bms_current", "31.9".into()),
                ("bms_power", "1697".into()),
            ]
        );
    }

    #[test]
    fn formats_negative_and_zero_current() {
        let r = Reading {
            voltage_mv: 50_000,
            soc: 50,
            remaining_mah: 20_000,
            capacity_mah: 200_000,
            current_ma: -12_300,
            power_mw: -615_000,
        };
        assert_eq!(r.values()[3], ("bms_current", "-12.3".into()));
        assert_eq!(r.values()[4], ("bms_power", "-615".into()));

        let r0 = Reading {
            voltage_mv: 50_000,
            soc: 50,
            remaining_mah: 20_000,
            capacity_mah: 200_000,
            current_ma: 0,
            power_mw: 0,
        };
        assert_eq!(r0.values()[3], ("bms_current", "0.0".into()));
        assert_eq!(r0.values()[4], ("bms_power", "0".into()));
    }

    fn found(name: &str, address: &str, rssi: i8, service: bool) -> Found {
        Found {
            name: name.into(),
            address: address.into(),
            random: false,
            rssi,
            service,
        }
    }

    #[test]
    fn candidates_put_likely_bms_first() {
        let list = candidates(vec![
            found("Phone", "01", -40, false),
            found("", "02", -30, true),
            found("JK-B2A24S", "03", -80, false),
            found("Battery", "04", -70, true),
            found("JK-B2A24S", "03", -60, false),
            found("TV", "05", -50, false),
        ]);
        let shown: Vec<_> = list.iter().map(|f| (f.address.as_str(), f.rssi)).collect();
        assert_eq!(shown, [("03", -60), ("04", -70), ("01", -40), ("05", -50)]);
        assert!(list[0].likely() && list[1].likely() && !list[2].likely());
    }

    #[test]
    fn jk_names_count_in_any_case() {
        assert!(found("jk_PB2A16S15P", "1", 0, false).likely());
        assert!(!found("Ajk", "1", 0, false).likely());
    }

    #[test]
    fn frames_with_a_wrong_checksum_are_dropped() {
        let mut frame = CELL_INFO_JK02_32S_V11;
        frame[100] ^= 1;
        assert_eq!(receive(&frame), None);
    }

    #[test]
    fn a_new_header_discards_a_broken_frame() {
        let mut assembler = Assembler::default();
        assert_eq!(assembler.push(&CELL_INFO_JK02_32S_V11[..120]), None);
        let mut result = None;
        for chunk in CELL_INFO_JK02_32S_V15.chunks(64) {
            result = assembler.push(chunk).or(result);
        }
        assert_eq!(
            result,
            Some(Frame::CellInfo(CELL_INFO_JK02_32S_V15.to_vec()))
        );
    }

    #[test]
    fn noise_without_a_header_never_grows_without_bound() {
        let mut assembler = Assembler::default();
        for _ in 0..100 {
            assert_eq!(assembler.push(&[0x11; 20]), None);
        }
        assert!(assembler.buffer.len() <= MAX_BUFFER);
    }

    fn discharging(remaining_mah: u32, current_ma: i32) -> Reading {
        Reading {
            voltage_mv: 52_000,
            soc: 50,
            remaining_mah,
            capacity_mah: 200_000,
            current_ma,
            power_mw: current_ma * 52,
        }
    }

    #[test]
    fn charge_time_is_what_is_missing_over_the_current_put_in() {
        assert_eq!(
            discharging(100_000, 20_000).charge_time_ms(),
            Some(5 * 3_600_000)
        );
    }

    #[test]
    fn charge_time_is_unknown_unless_really_charging_a_battery_not_full() {
        // At 52 V, 384 mA is 19.97 W: idle.
        for current_ma in [-15_000, 0, 384] {
            assert_eq!(
                discharging(100_000, current_ma).charge_time_ms(),
                None,
                "{current_ma}"
            );
        }
        assert_eq!(discharging(200_000, 5_000).charge_time_ms(), None, "full");
        assert!(discharging(100_000, 385).charge_time_ms().is_some());
    }

    #[test]
    fn runtime_is_what_is_left_over_the_current_drawn() {
        assert_eq!(
            discharging(100_000, -20_000).runtime_ms(),
            Some(5 * 3_600_000)
        );
        assert_eq!(
            discharging(60_000, -6_200).runtime_ms(),
            Some(60_000 * 3_600_000 / 6_200)
        );
    }

    #[test]
    fn runtime_is_unknown_unless_really_discharging() {
        // Charging, or idle: under 20 W (384 mA at 52 V is 19.97 W).
        for current_ma in [15_000, 0, -384] {
            assert_eq!(
                discharging(100_000, current_ma).runtime_ms(),
                None,
                "{current_ma}"
            );
        }
        assert!(discharging(100_000, -385).runtime_ms().is_some());
    }
}
