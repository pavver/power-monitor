//! Felicity Solar batteries over Wi-Fi. The battery's Wi-Fi module answers
//! on TCP port 53970, both on the home network and on its own access point
//! (named `F` and the module's serial, password `12345678`), which stays up
//! after it joined a network. A command is plain ASCII with no line end;
//! the answer is one JSON object, which never nests `{}`, so it ends at the
//! first `}`. After reading it the client writes `.`.
//!
//! Joining the battery to a network is what the vendor's app does on its
//! access point: `wifiGet debug` answers with a `count`, which is added to
//! each word of the app's TEA key, and the network then goes encrypted with
//! it (see `join_message`). Taken from the Fsolar app (com.felicity.solar):
//! the command in its Java code, the cipher and the key in its
//! libfls-native-lib.so.

use std::io::{Read, Write};
use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::battery::Reading;
use crate::form;

pub const PORT: u16 = 53970;
/// What the module's access point lets in, as the vendor prints it.
pub const AP_PASSWORD: &str = "12345678";
/// The present values.
pub const REAL: &[u8] = b"wifilocalMonitor:get dev real infor";
/// What the battery is: serials, type, versions.
pub const BASIC: &[u8] = b"wifilocalMonitor:get dev basice infor";
/// The key for `join_message`.
pub const DEBUG: &[u8] = b"wifiGet debug";
/// Written back after each answer.
pub const ACK: &[u8] = b".";
/// Longer than any answer seen (about 1 KB): something is wrong.
const MAX_ANSWER: usize = 4096;
/// The app's TEA key; the `count` of `wifiGet debug` is added to each word.
const KEY: [u32; 4] = [0x0008_5322, 0x001F_2231, 0x05F9_8231, 0x054F_2297];
const DELTA: u32 = 0x9E37_79B9;

/// The module's serial when `ssid` is a Felicity battery's access point:
/// `F` and digits (`F074504823026120237`), the `wifiSN` it reports.
pub fn serial_of_ssid(ssid: &str) -> Option<&str> {
    let digits = ssid.strip_prefix('F')?;
    let digits_only = digits.bytes().all(|b| b.is_ascii_digit());
    (digits_only && (10..=24).contains(&digits.len())).then_some(ssid)
}

/// A battery a search came upon: on the home network (`address`), on the
/// air with its own access point (`rssi`), or both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub serial: String,
    pub address: Option<Ipv4Addr>,
    pub rssi: Option<i8>,
}

/// Batteries among the access points heard (name, signal).
pub fn on_air<'a>(networks: impl IntoIterator<Item = (&'a str, i8)>) -> Vec<Found> {
    let mut found = Vec::new();
    for (ssid, rssi) in networks {
        if let Some(serial) = serial_of_ssid(ssid) {
            add(
                &mut found,
                Found {
                    serial: serial.to_string(),
                    address: None,
                    rssi: Some(rssi),
                },
            );
        }
    }
    found
}

/// Adds `more` to `found`, as one entry per battery.
pub fn add(found: &mut Vec<Found>, more: Found) {
    match found.iter_mut().find(|f| f.serial == more.serial) {
        Some(known) => {
            known.address = more.address.or(known.address);
            known.rssi = match (known.rssi, more.rssi) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        }
        None => found.push(more),
    }
}

/// The other addresses of `own`'s /24, where a home network's battery is.
pub fn neighbours(own: Ipv4Addr) -> impl Iterator<Item = Ipv4Addr> {
    let [a, b, c, _] = own.octets();
    (1..=254)
        .map(move |d| Ipv4Addr::new(a, b, c, d))
        .filter(move |address| *address != own)
}

/// The battery chosen on the page: its module's serial, and where it was
/// last found on the home network (the router may give it another address).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub serial: String,
    pub address: Option<Ipv4Addr>,
}

impl Saved {
    /// `serial=F…&address=192.168.1.20`; `None` unless `serial` is a module's.
    pub fn from_form(body: &str) -> Option<Self> {
        let fields = form::parse(body);
        let serial = serial_of_ssid(form::field(&fields, "serial"))?.to_string();
        let address = form::field(&fields, "address").parse().ok();
        Some(Self { serial, address })
    }

    pub fn to_form(&self) -> String {
        let address = self.address.map(|a| a.to_string()).unwrap_or_default();
        form::encode(&[("serial", &self.serial), ("address", &address)])
    }
}

/// How far an answer has come.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<'a> {
    /// Not whole yet: read on.
    Partial,
    /// The JSON object, up to its `}`.
    Whole(&'a [u8]),
    /// No end in sight: give up on this connection.
    TooLong,
}

/// What `received` holds so far.
pub fn answer(received: &[u8]) -> Answer<'_> {
    match received.iter().position(|&b| b == b'}') {
        Some(end) if end < MAX_ANSWER => Answer::Whole(&received[..=end]),
        Some(_) => Answer::TooLong,
        None if received.len() >= MAX_ANSWER => Answer::TooLong,
        None => Answer::Partial,
    }
}

/// The longest a whole answer may take, however it trickles in: while the
/// radio is on a battery's access point, nothing else reaches the device.
pub const WHOLE_ANSWER: std::time::Duration = std::time::Duration::from_secs(15);

/// Sends `command` and reads the answer, then acknowledges it, within
/// `WHOLE_ANSWER`; each read is bounded by the stream's own timeout.
pub fn ask(stream: &mut (impl Read + Write), command: &[u8]) -> Result<Vec<u8>, String> {
    ask_within(stream, command, WHOLE_ANSWER)
}

/// `ask`, with the whole answer due `within`.
pub fn ask_within(
    stream: &mut (impl Read + Write),
    command: &[u8],
    within: std::time::Duration,
) -> Result<Vec<u8>, String> {
    let started = std::time::Instant::now();
    stream.write_all(command).map_err(|e| e.to_string())?;
    let mut received = Vec::new();
    let mut chunk = [0; 512];
    loop {
        match answer(&received) {
            Answer::Whole(json) => {
                let json = json.to_vec();
                // Best effort: the answer is in already.
                let _ = stream.write_all(ACK);
                return Ok(json);
            }
            Answer::TooLong => return Err("батарея надіслала забагато".into()),
            Answer::Partial => {}
        }
        if started.elapsed() >= within {
            return Err(SILENT.into());
        }
        let read = stream.read(&mut chunk).map_err(said)?;
        if read == 0 {
            return Err("батарея закрила з'єднання".into());
        }
        received.extend_from_slice(&chunk[..read]);
    }
}

const SILENT: &str = "батарея не відповіла вчасно";

/// A read error as the page says it: a timeout is the battery's silence.
fn said(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => SILENT.into(),
        _ => error.to_string(),
    }
}

/// Joins the battery to `ssid` over `stream`, a connection to its own
/// access point: asks for the key, then sends the network.
pub fn join(
    stream: &mut (impl Read + Write),
    ssid: &str,
    password: &str,
    offset_min: i32,
) -> Result<(), String> {
    let answer = ask(stream, DEBUG)?;
    let key = key(&answer).ok_or("батарея не дала ключа")?;
    stream
        .write_all(&join_message(ssid, password, offset_min, key))
        .map_err(|e| e.to_string())
}

/// The battery as `BASIC` tells it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Basic {
    /// The Wi-Fi module's serial: its access point's name.
    #[serde(rename = "wifiSN")]
    pub wifi_serial: String,
    /// The battery's own serial.
    #[serde(rename = "DevSN", default)]
    pub serial: String,
    #[serde(rename = "Type", default)]
    pub kind: i64,
    #[serde(rename = "SubType", default)]
    pub sub_kind: i64,
    #[serde(default)]
    pub version: String,
}

/// `BASIC`'s answer; `None` from anything that is not a Felicity module.
pub fn basic(json: &[u8]) -> Option<Basic> {
    serde_json::from_slice::<Basic>(json)
        .ok()
        .filter(|basic| serial_of_ssid(&basic.wifi_serial).is_some())
}

/// The key `DEBUG` answers with, and whether the module said its version
/// (`v`): then the app gives the time zone in minutes, else in hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub count: u32,
    pub versioned: bool,
}

/// `DEBUG`'s answer.
pub fn key(json: &[u8]) -> Option<Key> {
    #[derive(Deserialize)]
    struct Raw {
        count: i64,
        v: Option<serde_json::Value>,
    }
    let raw: Raw = serde_json::from_slice(json).ok()?;
    let versioned = raw
        .v
        .is_some_and(|v| v.as_str().map_or(!v.is_null(), |s| !s.is_empty()));
    Some(Key {
        count: u32::try_from(raw.count).ok()?,
        versioned,
    })
}

/// The command that joins the battery to `ssid`, encrypted as the app
/// does: `WifiNetwork config AP:<ssid>##<password>##<zone>`, padded with
/// `\r` to whole 8-byte blocks, TEA with `KEY` plus `key.count`.
/// `offset_min`: the local time's offset from UTC.
pub fn join_message(ssid: &str, password: &str, offset_min: i32, key: Key) -> Vec<u8> {
    let zone = if key.versioned {
        format!("timeZMin##{}", signed(offset_min, 4))
    } else {
        format!("time##{}", signed(offset_min / 60, 2))
    };
    let mut text = format!("WifiNetwork config AP:{ssid}##{password}##{zone}").into_bytes();
    text.resize(text.len().div_ceil(8) * 8, b'\r');
    let words = KEY.map(|word| word.wrapping_add(key.count));
    let (blocks, _) = text.as_chunks::<8>();
    blocks.iter().flat_map(|block| tea(block, words)).collect()
}

/// `+0120`, `-03`: a sign and `width` digits.
fn signed(value: i32, width: usize) -> String {
    let sign = if value < 0 { '-' } else { '+' };
    format!("{sign}{:0width$}", value.unsigned_abs())
}

/// One TEA block, big-endian words, 32 rounds.
fn tea(block: &[u8; 8], key: [u32; 4]) -> [u8; 8] {
    let word =
        |at: usize| u32::from_be_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    let (mut v0, mut v1) = (word(0), word(4));
    let mut sum = 0u32;
    for _ in 0..32 {
        sum = sum.wrapping_add(DELTA);
        v0 = v0.wrapping_add(mix(v1, sum, key[0], key[1]));
        v1 = v1.wrapping_add(mix(v0, sum, key[2], key[3]));
    }
    let mut out = [0; 8];
    out[..4].copy_from_slice(&v0.to_be_bytes());
    out[4..].copy_from_slice(&v1.to_be_bytes());
    out
}

fn mix(v: u32, sum: u32, a: u32, b: u32) -> u32 {
    (v << 4).wrapping_add(a) ^ v.wrapping_add(sum) ^ (v >> 5).wrapping_add(b)
}

/// `REAL`'s answer of a battery: pack voltage (mV) and current (0.1 A) in
/// `BattList`, charge (0.01 %) and capacity (mAh) in `BatsocList`. A
/// positive current charges (unchecked: the battery read was idle).
/// `None` without a voltage: the module answers zero while it starts.
pub fn reading(json: &[u8]) -> Option<Reading> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(rename = "BattList")]
        batt: Vec<Vec<Option<i64>>>,
        #[serde(rename = "BatsocList")]
        soc: Vec<Vec<Option<i64>>>,
    }
    let raw: Raw = serde_json::from_slice(json).ok()?;
    let at = |table: &[Vec<Option<i64>>], row: usize, col: usize| *table.get(row)?.get(col)?;
    let voltage_mv = u32::try_from(at(&raw.batt, 0, 0)?)
        .ok()
        .filter(|&mv| mv > 0)?;
    let current_ma = i32::try_from(at(&raw.batt, 1, 0)? * 100).ok()?;
    let soc = u8::try_from(at(&raw.soc, 0, 0)? / 100)
        .ok()
        .filter(|&soc| soc <= 100)?;
    let capacity_mah = u32::try_from(at(&raw.soc, 0, 2)?).ok()?;
    let power_mw = i64::from(voltage_mv) * i64::from(current_ma) / 1000;
    Some(Reading {
        voltage_mv,
        soc,
        remaining_mah: u32::try_from(u64::from(capacity_mah) * u64::from(soc) / 100).ok()?,
        capacity_mah,
        current_ma,
        power_mw: i32::try_from(power_mw).ok()?,
    })
}

#[cfg(test)]
mod tests;
