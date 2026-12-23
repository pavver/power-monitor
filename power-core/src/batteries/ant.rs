//! ANT BMS over Bluetooth LE, read-only (the newer protocol of the
//! ANT-BLE…ZMUB modules, as decoded by esphome-ant-bms). A frame is
//! `7E A1 <function> <address, 2 bytes> <length n> <n bytes>
//! <CRC-16/MODBUS of bytes 1..6+n, little-endian> AA 55`; the BMS answers a
//! status request with function 0x11.

use crate::battery::Reading;

const START: [u8; 2] = [0x7E, 0xA1];
const END: [u8; 2] = [0xAA, 0x55];
/// Start, function, address, length; then the data, the CRC and the end.
const HEAD: usize = 6;
const STATUS: u8 = 0x11;
/// Longer than any frame: something got lost, start over.
const MAX_BUFFER: usize = 512;
/// Where the cell voltages start in a status frame.
const CELLS_AT: usize = 34;

/// The status request (function 0x01, register 0, 0xBE bytes): the BMS
/// answers it once, so it is asked again for each reading.
pub fn status_request() -> Vec<u8> {
    frame(&[0xA1, 0x01, 0x00, 0x00, 0xBE])
}

/// `7E <body> <CRC of body> AA 55`.
fn frame(body: &[u8]) -> Vec<u8> {
    let mut frame = vec![START[0]];
    frame.extend_from_slice(body);
    frame.extend_from_slice(&crate::modbus::crc(body).to_le_bytes());
    frame.extend_from_slice(&END);
    frame
}

/// Glues notifications into whole status frames, dropping the rest.
#[derive(Debug, Default)]
pub struct Assembler {
    buffer: Vec<u8>,
}

impl Assembler {
    /// Adds a notification; a whole status frame with a right CRC once one
    /// is complete.
    pub fn push(&mut self, chunk: &[u8]) -> Option<Vec<u8>> {
        self.buffer.extend_from_slice(chunk);
        loop {
            let start = self.buffer.windows(2).position(|w| w == START);
            let Some(start) = start else {
                // Keep a last 7E: it may start the next frame.
                let keep = usize::from(self.buffer.last() == Some(&START[0]));
                self.buffer.drain(..self.buffer.len() - keep);
                return None;
            };
            self.buffer.drain(..start);
            if self.buffer.len() > MAX_BUFFER {
                self.buffer.clear();
                return None;
            }
            let length = HEAD + usize::from(*self.buffer.get(5)?) + 4;
            if self.buffer.len() < length {
                return None;
            }
            let frame: Vec<u8> = self.buffer.drain(..length).collect();
            if is_whole(&frame) && frame[2] == STATUS {
                return Some(frame);
            }
        }
    }
}

/// The CRC and the end are right.
fn is_whole(frame: &[u8]) -> bool {
    let data_end = frame.len() - 4;
    let crc = u16::from_le_bytes([frame[data_end], frame[data_end + 1]]);
    frame[data_end + 2..] == END && crate::modbus::crc(&frame[1..data_end]) == crc
}

/// The values of a whole status frame; `None` when its cells and sensors
/// leave no room for them. A positive current charges, as esphome-ant-bms
/// reads it: the module it was checked on stood idle.
pub fn reading(frame: &[u8]) -> Option<Reading> {
    let sensors = usize::from(*frame.get(8)?);
    let cells = usize::from(*frame.get(9)?);
    // Past the cells and the sensors: MOSFET and balancer temperatures,
    // then the battery.
    let at = CELLS_AT + 2 * cells + 2 * sensors + 4;
    let u16_at = |i: usize| Some(u16::from_le_bytes([*frame.get(i)?, *frame.get(i + 1)?]));
    let u32_at = |i: usize| Some(u32::from(u16_at(i)?) | u32::from(u16_at(i + 2)?) << 16);
    let voltage_mv = u32::from(u16_at(at)?) * 10;
    let current_ma = i32::from(u16_at(at + 2)? as i16) * 100;
    let power_mw = i32::try_from(i64::from(voltage_mv) * i64::from(current_ma) / 1_000).ok()?;
    Some(Reading {
        voltage_mv,
        soc: u8::try_from(u16_at(at + 4)?).ok()?,
        // In µAh.
        capacity_mah: u32_at(at + 12)? / 1_000,
        remaining_mah: u32_at(at + 16)? / 1_000,
        current_ma,
        power_mw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ant_frames::*;

    fn receive(frame: &[u8]) -> Option<Vec<u8>> {
        let mut assembler = Assembler::default();
        let mut result = None;
        for chunk in frame.chunks(20) {
            result = assembler.push(chunk).or(result);
        }
        result
    }

    #[test]
    fn the_status_request_is_the_one_the_bms_answered() {
        assert_eq!(
            status_request(),
            [0x7E, 0xA1, 0x01, 0x00, 0x00, 0xBE, 0x18, 0x55, 0xAA, 0x55]
        );
    }

    #[test]
    fn a_status_frame_reads_as_the_bms_app_shows_it() {
        let frame = receive(&STATUS_16ZMUB).unwrap();
        assert_eq!(
            reading(&frame),
            Some(Reading {
                // The 11 cells in use: 3.859 V on average.
                voltage_mv: 42_450,
                soc: 48,
                remaining_mah: 24_159,
                capacity_mah: 50_000,
                current_ma: 0,
                power_mw: 0,
            })
        );
    }

    #[test]
    fn current_and_power_keep_their_sign() {
        let mut frame = STATUS_16ZMUB.to_vec();
        // -12.5 A at 42.45 V.
        frame[70..72].copy_from_slice(&(-125_i16).to_le_bytes());
        let reading = reading(&frame).unwrap();
        assert_eq!((reading.current_ma, reading.power_mw), (-12_500, -530_625));
    }

    #[test]
    fn another_temperature_sensor_moves_the_battery_values_along() {
        let mut frame = STATUS_16ZMUB.to_vec();
        frame[8] = 3;
        // After the 13 cells and the two sensors there were.
        frame.splice(64..64, [0x0B, 0x00]);
        assert_eq!(reading(&frame), reading(&STATUS_16ZMUB));
    }

    #[test]
    fn a_frame_too_short_for_its_cells_has_no_reading() {
        assert_eq!(reading(&STATUS_16ZMUB[..70]), None);
        assert_eq!(reading(&STATUS_16ZMUB[..9]), None);
    }

    #[test]
    fn frames_with_a_wrong_crc_or_of_another_kind_are_dropped() {
        let mut broken = STATUS_16ZMUB;
        broken[100] ^= 1;
        assert_eq!(receive(&broken), None);
        assert_eq!(receive(&DEVICE_16ZMUB), None);
        let mut no_end = STATUS_16ZMUB;
        no_end[159] = 0;
        assert_eq!(receive(&no_end), None);
    }

    #[test]
    fn a_status_after_other_frames_and_noise_is_found() {
        let mut stream = vec![0x11, 0x7E, 0x00];
        stream.extend_from_slice(&DEVICE_16ZMUB);
        stream.extend_from_slice(&STATUS_16ZMUB);
        assert_eq!(receive(&stream), Some(STATUS_16ZMUB.to_vec()));
        // One push that fills the buffer to its limit still gives the frame.
        let mut full = STATUS_16ZMUB.to_vec();
        full.resize(MAX_BUFFER, 0);
        assert_eq!(
            Assembler::default().push(&full),
            Some(STATUS_16ZMUB.to_vec())
        );
        // Split right after its first byte.
        let mut assembler = Assembler::default();
        assert_eq!(assembler.push(&[0x00, 0x7E]), None);
        assert_eq!(
            assembler.push(&STATUS_16ZMUB[1..]),
            Some(STATUS_16ZMUB.to_vec())
        );
    }

    #[test]
    fn noise_never_grows_without_bound() {
        let mut assembler = Assembler::default();
        for _ in 0..100 {
            assert_eq!(assembler.push(&[0x7E, 0xA1, 0x11, 0, 0, 0xFF, 1, 2]), None);
        }
        assert!(assembler.buffer.len() <= MAX_BUFFER + 20);
    }
}
