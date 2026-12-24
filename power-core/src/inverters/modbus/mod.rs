//! Modbus RTU, the little an inverter on RS485 needs: a request for
//! holding registers and its reply.

use std::fmt;

/// Function 3, read holding registers.
const READ_HOLDING: u8 = 0x03;
/// Function 16, write multiple registers.
const WRITE_MULTIPLE: u8 = 0x10;
/// Set on the function of a reply that is an exception.
const EXCEPTION: u8 = 0x80;

/// Why a reply was not the registers asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The device refused, with the specification's exception code.
    Exception(u8),
    /// The bytes were damaged on the line.
    Crc,
    /// Another unit, function or size: not the answer to this request.
    Unexpected,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Exception(code) => write!(f, "пристрій відмовив (виняток Modbus {code})"),
            Error::Crc => f.write_str("відповідь пошкоджена (CRC)"),
            Error::Unexpected => f.write_str("відповідь не на цей запит"),
        }
    }
}

/// Modbus writes at most 123 registers in one request.
const MAX_WRITE: usize = 123;

/// The request that writes `values` to the registers of `unit` from
/// `start`. A request for more than `MAX_WRITE` registers does not build.
pub fn write_registers<const N: usize>(unit: u8, start: u16, values: &[u16; N]) -> Vec<u8> {
    const { assert!(N <= MAX_WRITE, "too many registers for one request") };
    let mut frame = vec![unit, WRITE_MULTIPLE];
    frame.extend_from_slice(&start.to_be_bytes());
    frame.extend_from_slice(&(N as u16).to_be_bytes());
    frame.push((N * 2) as u8);
    frame.extend(values.iter().flat_map(|value| value.to_be_bytes()));
    frame.extend_from_slice(&crc(&frame).to_le_bytes());
    frame
}

/// The request for `count` holding registers of `unit` from `start`.
pub fn read_holding(unit: u8, start: u16, count: u16) -> [u8; 8] {
    let [start_hi, start_lo] = start.to_be_bytes();
    let [count_hi, count_lo] = count.to_be_bytes();
    let body = [unit, READ_HOLDING, start_hi, start_lo, count_hi, count_lo];
    let [crc_lo, crc_hi] = crc(&body).to_le_bytes();
    let [a, b, c, d, e, f] = body;
    [a, b, c, d, e, f, crc_lo, crc_hi]
}

/// The registers in `reply` to `read_holding(unit, _, count)`; `None`
/// while more bytes are due.
pub fn registers(unit: u8, count: u16, reply: &[u8]) -> Result<Option<Vec<u16>>, Error> {
    let reply = past_glitch(reply);
    // An exception is five bytes; registers come after their byte count.
    let [address, function, third, ..] = *reply else {
        return Ok(None);
    };
    let exception = function == READ_HOLDING | EXCEPTION;
    let length = if exception { 5 } else { 5 + usize::from(third) };
    let Some(frame) = reply.get(..length) else {
        return Ok(None);
    };
    if crc(frame) != 0 {
        return Err(Error::Crc);
    }
    if address != unit {
        return Err(Error::Unexpected);
    }
    if exception {
        return Err(Error::Exception(third));
    }
    if function != READ_HOLDING || usize::from(third) != 2 * usize::from(count) {
        return Err(Error::Unexpected);
    }
    let (words, _) = frame[3..length - 2].as_chunks::<2>();
    Ok(Some(words.iter().map(|w| u16::from_be_bytes(*w)).collect()))
}

/// `reply` from its first byte that can be a unit's address (1..=247): a
/// line turning round often shows a 0x00 or 0xFF before the reply.
pub fn past_glitch(reply: &[u8]) -> &[u8] {
    let start = reply
        .iter()
        .position(|byte| (1..=247).contains(byte))
        .unwrap_or(reply.len());
    &reply[start..]
}

/// The answers to blocks of registers read one after another, by address.
pub struct Registers<'a> {
    blocks: &'a [(u16, u16)],
    answers: &'a [Vec<u16>],
}

impl<'a> Registers<'a> {
    /// `answers` to `blocks` (`(start, count)`), in their order.
    pub fn new(blocks: &'a [(u16, u16)], answers: &'a [Vec<u16>]) -> Self {
        Self { blocks, answers }
    }

    /// The register at `address`; `None` if no block holds it, or its
    /// answer is missing or short.
    pub fn word(&self, address: u16) -> Option<u16> {
        self.blocks
            .iter()
            .zip(self.answers)
            .find(|((start, count), _)| (*start..start + count).contains(&address))
            .and_then(|((start, _), words)| words.get(usize::from(address - start)))
            .copied()
    }

    /// The register at `address` read as a signed 16-bit number.
    pub fn signed(&self, address: u16) -> Option<i32> {
        self.word(address).map(|w| i32::from(w as i16))
    }
}

/// The CRC of `bytes`; over a whole frame, its own CRC included, zero.
pub fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |crc, _| {
            if crc & 1 == 1 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            }
        })
    })
}

#[cfg(test)]
mod tests;
