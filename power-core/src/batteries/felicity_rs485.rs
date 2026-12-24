//! A Felicity battery on its RS485 port (RJ45 5 = B, 6 = A, 9600 baud,
//! protocol "LIB", DIP address 1–15): Modbus function 3, but the reply
//! counts registers, not bytes, in a 16-bit field: `id 03 count_hi
//! count_lo data… crc`. Registers 37–53 hold what a reading needs, as
//! KrzysztofHajdamowicz/felicity-battery-modbus found on FLB48314 packs.

use crate::battery::Reading;
use crate::modbus::{self, Error};

pub const BAUD: u32 = 9600;
/// The DIP addresses a pack answers at.
pub const ADDRESSES: std::ops::RangeInclusive<u8> = 1..=15;

/// The block asked: the sensors' count and temperatures, then currents,
/// voltage, charge and capacity.
const START: u16 = 37;
const COUNT: u16 = 17;
const FUNCTION: u8 = 0x03;

pub fn request(address: u8) -> [u8; 8] {
    modbus::read_holding(address, START, COUNT)
}

/// The block's registers from what came; `Ok(None)` while more is due.
/// About one reply in ten comes a byte short: it fails its CRC.
pub fn registers(address: u8, reply: &[u8]) -> Result<Option<Vec<u16>>, Error> {
    let reply = modbus::past_glitch(reply);
    let [count_hi, count_lo] = COUNT.to_be_bytes();
    let length = 4 + 2 * usize::from(COUNT) + 2;
    match reply {
        [] | [_] => return Ok(None),
        [id, function, code, ..] if *id == address && *function == FUNCTION | 0x80 => {
            return match reply.len() {
                5.. if modbus::crc(&reply[..5]) == 0 => Err(Error::Exception(*code)),
                5.. => Err(Error::Crc),
                _ => Ok(None),
            }
        }
        _ if reply.len() < length => return Ok(None),
        _ => {}
    }
    let frame = &reply[..length];
    if modbus::crc(frame) != 0 {
        return Err(Error::Crc);
    }
    if frame[..4] != [address, FUNCTION, count_hi, count_lo] {
        return Err(Error::Unexpected);
    }
    Ok(Some(
        frame[4..length - 2]
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect(),
    ))
}

/// The reading in the block: charge current at 48 and discharge at 49 in
/// 0.1 A (plus charges), the voltage at 50 (mV on FLB48314, 0.1 V by the
/// specification: told apart by size), the charge at 51 and the capacity
/// in mAh at 52–53, high word first.
pub fn reading(registers: &[u16]) -> Option<Reading> {
    let at = |register: u16| registers.get(usize::from(register - START)).copied();
    let charge = i32::from(at(48)?);
    let discharge = i32::from(at(49)? as i16).abs();
    let current_ma = (charge - discharge) * 100;
    let voltage_mv = match u32::from(at(50)?) {
        tenths @ ..=1000 => tenths * 100,
        mv => mv,
    };
    let soc = u8::try_from(at(51)?).ok().filter(|&soc| soc <= 100)?;
    let capacity_mah = u32::from(at(52)?) << 16 | u32::from(at(53)?);
    Reading::from_percent(voltage_mv, current_ma, soc, capacity_mah)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack at address 1, charging at 0.3 A (the project's capture).
    const REPLY: [u8; 40] = [
        0x01, 0x03, 0x00, 0x11, 0x00, 0x04, 0x0b, 0xc4, 0x0b, 0xc4, 0x0b, 0xc4, 0x0b, 0xc4, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00,
        0xd0, 0xc0, 0x00, 0x5f, 0x00, 0x05, 0x57, 0x30, 0x7a, 0xb9,
    ];

    #[test]
    fn the_request_is_the_one_packs_answer() {
        assert_eq!(request(1), [0x01, 0x03, 0x00, 0x25, 0x00, 0x11, 0x94, 0x0d]);
    }

    #[test]
    fn a_captured_reply_reads() {
        let words = registers(1, &REPLY).unwrap().unwrap();
        assert_eq!(words.len(), 17);
        assert_eq!(
            reading(&words),
            Some(Reading {
                voltage_mv: 53_440,
                soc: 95,
                remaining_mah: 332_500,
                capacity_mah: 350_000,
                current_ma: 300,
                power_mw: 16_032,
            })
        );
    }

    #[test]
    fn a_line_glitch_before_the_reply_is_passed_over() {
        let mut line = vec![0x00];
        line.extend_from_slice(&REPLY);
        assert_eq!(registers(1, &line), registers(1, &REPLY));
        let exception = [0xFF, 0x01, 0x83, 0x02, 0xc0, 0xf1];
        assert_eq!(registers(1, &exception), Err(Error::Exception(2)));
    }

    #[test]
    fn a_reply_not_whole_waits_and_a_short_or_foreign_one_fails() {
        assert_eq!(registers(1, &REPLY[..39]), Ok(None));
        assert_eq!(registers(1, &[]), Ok(None));
        // The leading address lost: the rest shifted, the CRC wrong.
        let mut shifted = REPLY[1..].to_vec();
        shifted.push(0);
        assert_eq!(registers(1, &shifted), Err(Error::Crc));
        assert_eq!(registers(2, &REPLY), Err(Error::Unexpected));
        let exception = [0x01, 0x83, 0x02, 0xc0, 0xf1];
        assert_eq!(registers(1, &exception), Err(Error::Exception(2)));
        assert_eq!(registers(1, &exception[..4]), Ok(None));
        assert_eq!(
            registers(1, &[0x01, 0x83, 0x02, 0x00, 0x00]),
            Err(Error::Crc)
        );
    }

    #[test]
    fn discharge_is_minus_and_tenths_of_a_volt_are_told_apart() {
        let mut words = registers(1, &REPLY).unwrap().unwrap();
        words[48 - 37] = 0;
        words[49 - 37] = (-125i16) as u16;
        words[50 - 37] = 532;
        let reading = reading(&words).unwrap();
        assert_eq!((reading.current_ma, reading.voltage_mv), (-12_500, 53_200));
        assert_eq!(reading.power_mw, -665_000);
        words[49 - 37] = 125;
        assert_eq!(super::reading(&words).unwrap().current_ma, -12_500);
        words[51 - 37] = 101;
        assert_eq!(super::reading(&words), None);
        assert_eq!(super::reading(&words[..10]), None);
    }
}
