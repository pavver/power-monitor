//! Which BMS a Bluetooth device is: known by its name in the advertising,
//! and for certain by asking it in each known protocol and seeing which one
//! it answers. A kind is known here even before a driver reads it, so a
//! board can say which feature its BMS needs.

use serde::Serialize;

/// The GATT service and characteristic the known BMS modules talk through.
pub const SERVICE: u16 = 0xFFE0;
pub const CHARACTERISTIC: u16 = 0xFFE1;

/// A BMS this firmware can tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Jk,
    Ant,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Jk, Kind::Ant];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Jk => "JK BMS",
            Kind::Ant => "ANT BMS",
        }
    }

    /// The feature that reads it (power_core::features); `None` while no
    /// driver does.
    pub fn feature(self) -> Option<&'static str> {
        match self {
            Kind::Jk => Some("bms-jk"),
            Kind::Ant => None,
        }
    }

    /// The kind an advertised name says, in any case: `JK-B2A24S`,
    /// `jk_PB2A16S15P`, `ANT-BLE16ZMUB`.
    pub fn by_name(name: &str) -> Option<Kind> {
        let starts = |prefix: &str| {
            name.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        };
        if starts("jk") {
            Some(Kind::Jk)
        } else if starts("ant-ble") || starts("ant_ble") {
            Some(Kind::Ant)
        } else {
            None
        }
    }

    /// What to write to FFE1 for it to answer.
    pub fn probe(self) -> Vec<u8> {
        match self {
            Kind::Jk => crate::jk::command(crate::jk::Request::DeviceInfo).to_vec(),
            // Read the status (function 0x01, register 0, 0xBE bytes).
            Kind::Ant => ant_frame(&[0xA1, 0x01, 0x00, 0x00, 0xBE]),
        }
    }

    /// Whether `received` (the notifications after `probe`, glued) is its
    /// answer.
    pub fn answers(self, received: &[u8]) -> bool {
        let start: &[u8] = match self {
            Kind::Jk => &[0x55, 0xAA, 0xEB, 0x90],
            // A status frame: start, the BMS's side, status.
            Kind::Ant => &[0x7E, 0xA1, 0x11],
        };
        received.windows(start.len()).any(|window| window == start)
    }
}

/// `7E <body> <CRC-16/MODBUS of body, little-endian> AA 55`.
fn ant_frame(body: &[u8]) -> Vec<u8> {
    let crc = body.iter().fold(0xFFFF_u16, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |crc, _| {
            if crc & 1 == 1 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            }
        })
    });
    let mut frame = vec![0x7E];
    frame.extend_from_slice(body);
    frame.extend_from_slice(&crc.to_le_bytes());
    frame.extend_from_slice(&[0xAA, 0x55]);
    frame
}

/// A Bluetooth device heard while looking for the BMS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub name: String,
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    pub random: bool,
    pub rssi: i8,
    /// Advertises the service BMS modules talk through (FFE0).
    pub service: bool,
    /// What it is: by its name when heard, for certain once asked.
    pub kind: Option<Kind>,
    /// It answered in the protocol of `kind`.
    pub confirmed: bool,
}

impl Found {
    /// Looks like a BMS: offers the service or carries a known name.
    pub fn likely(&self) -> bool {
        self.service || self.kind.is_some()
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

impl Found {
    /// What the page shows of it: with its kind, the kind's name and the
    /// feature that reads it.
    pub fn view(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name, "address": self.address, "random": self.random, "rssi": self.rssi,
            "likely": self.likely(), "kind": self.kind, "confirmed": self.confirmed,
            "title": self.kind.map(Kind::title), "feature": self.kind.and_then(Kind::feature),
        })
    }
}

/// How many of the likely ones are asked after a search: each takes a few
/// seconds, and the others are not BMS.
pub const ASKED_AT_MOST: usize = 4;

/// The kinds to ask `found` in: the one its name says first, then the rest.
pub fn ask_order(found: &Found) -> Vec<Kind> {
    let mut kinds = Vec::from(Kind::ALL);
    kinds.sort_by_key(|&kind| Some(kind) != found.kind);
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, address: &str, rssi: i8, service: bool) -> Found {
        Found {
            name: name.into(),
            address: address.into(),
            random: false,
            rssi,
            service,
            kind: Kind::by_name(name),
            confirmed: false,
        }
    }

    #[test]
    fn names_tell_the_kind_in_any_case() {
        assert_eq!(Kind::by_name("JK-B2A24S"), Some(Kind::Jk));
        assert_eq!(Kind::by_name("jk_PB2A16S15P"), Some(Kind::Jk));
        assert_eq!(Kind::by_name("ANT-BLE16ZMUB"), Some(Kind::Ant));
        assert_eq!(Kind::by_name("ant_ble24"), Some(Kind::Ant));
        assert_eq!(Kind::by_name("Ajk"), None);
        assert_eq!(Kind::by_name("ANTENNA"), None);
        assert_eq!(Kind::by_name("j"), None);
    }

    #[test]
    fn the_ant_status_request_is_the_one_a_16s_module_answered() {
        // Sent to ANT-BLE16ZMUB on 2026-12-16; it answered with a status frame.
        assert_eq!(
            Kind::Ant.probe(),
            [0x7E, 0xA1, 0x01, 0x00, 0x00, 0xBE, 0x18, 0x55, 0xAA, 0x55]
        );
        assert_eq!(Kind::Jk.probe()[..5], [0xAA, 0x55, 0x90, 0xEB, 0x97]);
    }

    #[test]
    fn each_kind_knows_only_its_own_answer() {
        // The start of that module's answer, and of a JK device info frame.
        let ant = [0x7E, 0xA1, 0x11, 0x00, 0x00, 0x96, 0x05, 0x05];
        let jk = [0x00, 0x55, 0xAA, 0xEB, 0x90, 0x03, 0x01];
        assert!(Kind::Ant.answers(&ant) && !Kind::Ant.answers(&jk));
        assert!(Kind::Jk.answers(&jk) && !Kind::Jk.answers(&ant));
        // Its own request echoed back is no answer.
        assert!(!Kind::Ant.answers(&Kind::Ant.probe()));
        assert!(!Kind::Jk.answers(&Kind::Jk.probe()));
        assert!(!Kind::Jk.answers(&[]));
    }

    #[test]
    fn every_feature_a_kind_names_is_in_the_catalog_and_in_the_bms_group() {
        for kind in Kind::ALL {
            if let Some(id) = kind.feature() {
                let feature = crate::features::CATALOG.iter().find(|f| f.id == id);
                assert_eq!(
                    feature.and_then(|f| f.group),
                    Some(crate::features::Group::Bms),
                    "{id}"
                );
            }
        }
        assert_eq!(Kind::Ant.feature(), None);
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
            found("ANT-BLE16ZMUB", "06", -90, false),
        ]);
        let shown: Vec<_> = list.iter().map(|f| (f.address.as_str(), f.rssi)).collect();
        assert_eq!(
            shown,
            [
                ("03", -60),
                ("04", -70),
                ("06", -90),
                ("01", -40),
                ("05", -50)
            ]
        );
        assert!(list[2].likely() && !list[3].likely());
    }

    #[test]
    fn the_page_sees_the_kind_and_the_feature_that_reads_it() {
        let mut ant = found("ANT-BLE16ZMUB", "16:AA:22:02:23:45", -79, true);
        ant.confirmed = true;
        let view = ant.view();
        assert_eq!(view["kind"], "ant");
        assert_eq!(view["title"], "ANT BMS");
        assert_eq!(view["feature"], serde_json::Value::Null);
        assert_eq!(view["confirmed"], true);
        assert_eq!(view["likely"], true);
        assert_eq!(view["address"], "16:AA:22:02:23:45");
        let jk = found("JK-B2A24S", "1", 0, false).view();
        assert_eq!(
            (jk["feature"].as_str(), jk["confirmed"].as_bool()),
            (Some("bms-jk"), Some(false))
        );
        let phone = found("Phone", "2", 0, false).view();
        assert_eq!(
            (phone["kind"].is_null(), phone["title"].is_null()),
            (true, true)
        );
    }

    #[test]
    fn a_device_is_asked_first_in_the_protocol_its_name_says() {
        assert_eq!(
            ask_order(&found("ANT-BLE16ZMUB", "1", 0, true)),
            [Kind::Ant, Kind::Jk]
        );
        assert_eq!(ask_order(&found("JK-B2A24S", "1", 0, true)), Kind::ALL);
        assert_eq!(ask_order(&found("Battery", "1", 0, true)), Kind::ALL);
    }
}
