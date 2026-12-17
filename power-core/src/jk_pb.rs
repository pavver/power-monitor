//! A JK-PB (the inverter BMS) on its parallel bus, RS485-2 at 115200
//! baud: the pack, at its DIP address 1–15, answers a Modbus write of 0 to
//! 0x1620 with the same 300-byte JK02 frame it sends over Bluetooth
//! (power_core::jk), then the write's acknowledgement. 0x161C brings the
//! device info frame. Address 0 is the bus master's: such a pack polls the
//! others itself and is not asked.

use crate::jk::{Assembler, Frame, FRAME_LEN, HEADER};
use crate::modbus;

pub const BAUD: u32 = 115_200;
/// The DIP addresses a pack answers at.
pub const ADDRESSES: std::ops::RangeInclusive<u8> = 1..=15;

const CELL_INFO: u16 = 0x1620;
const DEVICE_INFO: u16 = 0x161C;

/// What a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    CellInfo,
    DeviceInfo,
}

pub fn request(address: u8, ask: Ask) -> Vec<u8> {
    let register = match ask {
        Ask::CellInfo => CELL_INFO,
        Ask::DeviceInfo => DEVICE_INFO,
    };
    modbus::write_registers(address, register, &[0])
}

/// The JK02 frame in what came, from its header on: what a transceiver
/// echoed or padded before it is skipped. `None` while it is not whole,
/// or if its checksum is wrong.
pub fn frame(received: &[u8]) -> Option<Frame> {
    let start = received.windows(HEADER.len()).position(|w| w == HEADER)?;
    let frame = received.get(start..start + FRAME_LEN)?;
    Assembler::default().push(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jk::{self, Layout};
    use crate::jk_frames::{CELL_INFO_JK02_32S_V15, DEVICE_INFO_JK02_32S_V15};

    #[test]
    fn requests_are_writes_of_zero() {
        assert_eq!(
            request(1, Ask::CellInfo),
            [0x01, 0x10, 0x16, 0x20, 0x00, 0x01, 0x02, 0x00, 0x00, 0xD6, 0xF1]
        );
        assert_eq!(
            request(1, Ask::DeviceInfo),
            [0x01, 0x10, 0x16, 0x1C, 0x00, 0x01, 0x02, 0x00, 0x00, 0xD3, 0xCD]
        );
    }

    /// The request's echo, the frame and the acknowledgement, as a
    /// transceiver that hears itself passes them on.
    fn reply(frame: &[u8]) -> Vec<u8> {
        let mut bytes = request(1, Ask::CellInfo);
        bytes.extend_from_slice(frame);
        bytes.extend_from_slice(&[0x01, 0x10, 0x16, 0x20, 0x00, 0x01, 0x04, 0x4B]);
        bytes
    }

    #[test]
    fn the_frame_is_found_after_an_echo_and_reads_as_over_bluetooth() {
        let bytes = reply(&CELL_INFO_JK02_32S_V15);
        let Some(Frame::CellInfo(found)) = frame(&bytes) else {
            panic!("no cell info")
        };
        assert_eq!(found, CELL_INFO_JK02_32S_V15);
        let reading = jk::reading(&found, Layout::Cells32);
        assert_eq!(
            reading,
            jk::reading(&CELL_INFO_JK02_32S_V15, Layout::Cells32)
        );
        assert!(matches!(
            frame(&reply(&DEVICE_INFO_JK02_32S_V15)),
            Some(Frame::DeviceInfo(_))
        ));
    }

    #[test]
    fn a_frame_not_yet_whole_or_damaged_is_none() {
        let bytes = reply(&CELL_INFO_JK02_32S_V15);
        assert_eq!(frame(&bytes[..11 + FRAME_LEN - 1]), None);
        assert!(frame(&bytes[..11 + FRAME_LEN]).is_some());
        assert_eq!(frame(&bytes[..11]), None);
        let mut damaged = bytes.clone();
        damaged[11 + 100] ^= 0x01;
        assert_eq!(frame(&damaged), None);
    }
}
