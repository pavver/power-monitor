use super::*;

/// A battery's answer to `REAL`, shaped as a 16-cell FLA48300 answered
/// (ha-felicity-solar-local's fixture), with a current flowing.
const REAL_ANSWER: &[u8] = br#"{"CommVer":1,"wifiSN":"F072604830000000000","modID":1,"date":"20260908160740","DevSN":"072604830000000000","Type":112,"SubType":7300,"workM":0,"Estate":9152,"Bfault":0,"Bwarn":4,"Bstate":9152,"BTemp":[[310,300],[256,257]],"Batt":[[56200],[-2],[null]],"Batsoc":[[10000,1000,300000]],"BattList":[[53120,65535],[-125,-1]],"BatsocList":[[4800,1000,230000]],"BatcelList":[[3569,3553],[]],"BMaxMin":[[3587,3443],[15,8]],"BmsCnt":219,"mosTem":36,"timeZMin":120}"#;

const BASIC_ANSWER: &[u8] = br#"{"CommVer":1,"version":"2.10","wifiSN":"F075704831426060274","COM":3,"iotType":3,"modID":1,"DevSN":"075704831426060274","Type":112,"SubType":7353,"DSwVer":65535,"M1SwVer":203,"M2SwVer":8,"DHwVer":0,"CtHwVer":0,"PwHwVer":65535}"#;

#[test]
fn a_battery_access_point_is_f_and_its_serial() {
    assert_eq!(
        serial_of_ssid("F074504823026120237"),
        Some("F074504823026120237")
    );
    assert_eq!(serial_of_ssid("F0123456789"), Some("F0123456789"));
    assert_eq!(serial_of_ssid("F012345678"), None, "too short");
    assert_eq!(
        serial_of_ssid("F0123456789012345678901234"),
        None,
        "too long"
    );
    assert_eq!(serial_of_ssid("F07450482302612023x"), None);
    assert_eq!(serial_of_ssid("AP_1224803635"), None);
    assert_eq!(serial_of_ssid("074504823026120237"), None);
    assert_eq!(serial_of_ssid(""), None);
}

#[test]
fn an_answer_ends_at_its_first_brace() {
    assert_eq!(answer(b""), Answer::Partial);
    assert_eq!(answer(b"{\"a\":[1,2]"), Answer::Partial);
    assert_eq!(answer(b"{\"a\":1}{\"b\":2}"), Answer::Whole(b"{\"a\":1}"));
    assert_eq!(answer(b"{\"a\":1}"), Answer::Whole(b"{\"a\":1}"));
}

#[test]
fn an_answer_with_no_end_in_sight_is_given_up() {
    let mut long = vec![b' '; MAX_ANSWER - 1];
    assert_eq!(answer(&long), Answer::Partial);
    long.push(b' ');
    assert_eq!(answer(&long), Answer::TooLong);
    let mut late = vec![b' '; MAX_ANSWER - 1];
    late.push(b'}');
    assert_eq!(answer(&late), Answer::Whole(&late[..]));
    late.insert(0, b' ');
    assert_eq!(answer(&late), Answer::TooLong);
}

#[test]
fn the_values_come_from_the_lists() {
    let reading = reading(REAL_ANSWER).unwrap();
    assert_eq!(
        reading,
        Reading {
            voltage_mv: 53_120,
            soc: 48,
            remaining_mah: 110_400,
            capacity_mah: 230_000,
            current_ma: -12_500,
            power_mw: -664_000,
        }
    );
}

#[test]
fn a_module_that_is_starting_has_no_reading() {
    let starting = String::from_utf8(REAL_ANSWER.to_vec())
        .unwrap()
        .replace("[[53120,65535]", "[[0,65535]");
    assert_eq!(reading(starting.as_bytes()), None);
    assert_eq!(
        reading(br#"{"BattList":[[53120]],"BatsocList":[[4800,1,230000]]}"#),
        None,
        "no current"
    );
    assert_eq!(
        reading(br#"{"BattList":[[53120],[1]],"BatsocList":[[10100,1,230000]]}"#),
        None,
        "over 100 %"
    );
    assert_eq!(
        reading(br#"{"BattList":[[53120],[1]],"BatsocList":[[10000,1,230000]]}"#).map(|r| r.soc),
        Some(100)
    );
    assert_eq!(
        reading(br#"{"BattList":[[null],[1]],"BatsocList":[[4800,1,230000]]}"#),
        None
    );
    assert_eq!(reading(BASIC_ANSWER), None);
    assert_eq!(reading(b"{"), None);
}

#[test]
fn the_basic_answer_says_whose_access_point_it_is() {
    let basic = basic(BASIC_ANSWER).unwrap();
    assert_eq!(basic.wifi_serial, "F075704831426060274");
    assert_eq!(basic.serial, "075704831426060274");
    assert_eq!((basic.kind, basic.sub_kind), (112, 7353));
    assert_eq!(basic.version, "2.10");
    assert_eq!(
        super::basic(br#"{"wifiSN":"AP_1"}"#),
        None,
        "not a Felicity module"
    );
    assert_eq!(super::basic(b"{}"), None);
}

#[test]
fn the_key_is_the_count_and_whether_a_version_came() {
    assert_eq!(
        key(br#"{"mode":1,"count":37,"v":"2.10"}"#),
        Some(Key {
            count: 37,
            versioned: true
        })
    );
    assert_eq!(
        key(br#"{"mode":1,"count":37,"v":""}"#),
        Some(Key {
            count: 37,
            versioned: false
        })
    );
    assert_eq!(
        key(br#"{"mode":1,"count":37,"v":3}"#),
        Some(Key {
            count: 37,
            versioned: true
        })
    );
    assert_eq!(
        key(br#"{"mode":1,"count":37,"v":null}"#),
        Some(Key {
            count: 37,
            versioned: false
        })
    );
    assert_eq!(
        key(br#"{"mode":1,"count":37}"#),
        Some(Key {
            count: 37,
            versioned: false
        })
    );
    assert_eq!(key(br#"{"mode":1,"count":-1}"#), None);
    assert_eq!(key(br#"{"mode":1}"#), None);
}

/// Checked against an independent transcription of libfls-native-lib.so
/// in Python (the session's tea_ref.py): same bytes.
#[test]
fn joining_is_encrypted_as_the_app_does() {
    let message = join_message(
        "Home",
        "secret12",
        120,
        Key {
            count: 37,
            versioned: true,
        },
    );
    assert_eq!(
        hex(&message),
        "c5752ac23be78b78ea67ac4bed4a8ba9bb3163d23010fa9def66c6c669379ae885f179e648e6cce5f75185c580937fc383b1ff5ba9a353e4"
    );
}

#[test]
fn tea_is_tea() {
    // The cipher's published test vector: zero key, zero block.
    assert_eq!(hex(&tea(&[0; 8], [0; 4])), "41ea3a0a94baa940");
}

#[test]
fn the_zone_goes_as_the_app_writes_it() {
    let plain = |offset, versioned| {
        let message = join_message(
            "H",
            "p",
            offset,
            Key {
                count: 0,
                versioned,
            },
        );
        decrypt(&message, KEY)
    };
    assert_eq!(
        plain(120, true),
        b"WifiNetwork config AP:H##p##timeZMin##+0120\r\r\r\r\r"
    );
    assert_eq!(
        plain(-330, true),
        b"WifiNetwork config AP:H##p##timeZMin##-0330\r\r\r\r\r"
    );
    assert_eq!(
        plain(180, false),
        b"WifiNetwork config AP:H##p##time##+03\r\r\r"
    );
    assert_eq!(
        plain(-60, false),
        b"WifiNetwork config AP:H##p##time##-01\r\r\r"
    );
    let exact = decrypt(
        &join_message(
            "Home",
            "pass",
            0,
            Key {
                count: 0,
                versioned: false,
            },
        ),
        KEY,
    );
    assert_eq!(
        exact,
        b"WifiNetwork config AP:Home##pass##time##+00\r\r\r\r\r"
    );
    assert_eq!(
        join_message(
            "Home1234",
            "p",
            0,
            Key {
                count: 0,
                versioned: false
            }
        )
        .len()
            % 8,
        0
    );
}

#[test]
fn the_count_changes_the_key() {
    let with = |count| {
        join_message(
            "H",
            "p",
            0,
            Key {
                count,
                versioned: false,
            },
        )
    };
    assert_ne!(with(0), with(1));
    assert_eq!(
        decrypt(&with(1), KEY.map(|w| w + 1)),
        decrypt(&with(0), KEY)
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decrypt(bytes: &[u8], key: [u32; 4]) -> Vec<u8> {
    let (blocks, _) = bytes.as_chunks::<8>();
    blocks
        .iter()
        .flat_map(|block| {
            let word = |at: usize| u32::from_be_bytes(block[at..at + 4].try_into().unwrap());
            let (mut v0, mut v1) = (word(0), word(4));
            let mut sum = DELTA.wrapping_mul(32);
            for _ in 0..32 {
                v1 = v1.wrapping_sub(mix(v0, sum, key[2], key[3]));
                v0 = v0.wrapping_sub(mix(v1, sum, key[0], key[1]));
                sum = sum.wrapping_sub(DELTA);
            }
            [v0.to_be_bytes(), v1.to_be_bytes()].concat()
        })
        .collect()
}

/// A battery on the other end: answers what it is given, in pieces.
struct Battery {
    answers: Vec<Vec<u8>>,
    pending: Vec<u8>,
    written: Vec<u8>,
    piece: usize,
}

impl Battery {
    fn answering(answers: &[&[u8]]) -> Self {
        Self {
            answers: answers.iter().map(|a| a.to_vec()).collect(),
            pending: Vec::new(),
            written: Vec::new(),
            piece: 7,
        }
    }
}

impl std::io::Write for Battery {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.written.extend_from_slice(bytes);
        if bytes != ACK && !self.answers.is_empty() {
            let next = self.answers.remove(0);
            self.pending.extend_from_slice(&next);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Battery {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let n = self.piece.min(self.pending.len()).min(into.len());
        into[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

#[test]
fn asking_reads_the_whole_answer_in_pieces_and_acknowledges_it() {
    let mut battery = Battery::answering(&[BASIC_ANSWER]);
    assert_eq!(ask(&mut battery, BASIC).unwrap(), BASIC_ANSWER);
    assert_eq!(battery.written, [BASIC, ACK].concat());
}

#[test]
fn an_answer_cut_short_is_an_error() {
    let mut battery = Battery::answering(&[b"{\"a\":"]);
    assert!(ask(&mut battery, REAL).unwrap_err().contains("закрила"));
    let mut silent = Battery::answering(&[]);
    assert!(ask(&mut silent, REAL).is_err());
    let mut endless = Battery::answering(&[&[b' '; MAX_ANSWER + 10]]);
    assert!(ask(&mut endless, REAL).unwrap_err().contains("забагато"));
}

#[test]
fn joining_asks_for_the_key_then_sends_the_network_with_it() {
    let mut battery = Battery::answering(&[br#"{"mode":1,"count":37,"v":"2.10"}"#]);
    join(&mut battery, "Home", "secret12", 120).unwrap();
    let sent = join_message(
        "Home",
        "secret12",
        120,
        Key {
            count: 37,
            versioned: true,
        },
    );
    assert_eq!(battery.written, [DEBUG, ACK, &sent].concat());

    let mut keyless = Battery::answering(&[br#"{"mode":1}"#]);
    assert!(join(&mut keyless, "Home", "p", 0)
        .unwrap_err()
        .contains("ключа"));
    assert_eq!(
        keyless.written,
        [DEBUG, ACK].concat(),
        "nothing sent without a key"
    );
}

#[test]
fn the_chosen_battery_is_kept_with_its_last_address() {
    let saved = Saved {
        serial: "F074504823026120237".into(),
        address: Some(Ipv4Addr::new(192, 168, 1, 20)),
    };
    assert_eq!(
        saved.to_form(),
        "serial=F074504823026120237&address=192.168.1.20"
    );
    assert_eq!(Saved::from_form(&saved.to_form()), Some(saved.clone()));
    let unplaced = Saved {
        address: None,
        ..saved
    };
    assert_eq!(unplaced.to_form(), "serial=F074504823026120237&address=");
    assert_eq!(Saved::from_form(&unplaced.to_form()), Some(unplaced));
    assert_eq!(Saved::from_form("serial=AP_1&address=1.2.3.4"), None);
    assert_eq!(Saved::from_form(""), None);
}

#[test]
fn batteries_on_the_air_are_the_f_access_points() {
    let heard = on_air([
        ("AP_1224803635", -15),
        ("F074504823026120237", -21),
        ("TP-Link_C372", -62),
        ("F074504823026120237", -30),
    ]);
    assert_eq!(
        heard,
        vec![Found {
            serial: "F074504823026120237".into(),
            address: None,
            rssi: Some(-21)
        }]
    );
}

#[test]
fn a_battery_found_twice_is_one_entry_with_both() {
    let serial = || "F0123456789".to_string();
    let mut found = vec![Found {
        serial: serial(),
        address: None,
        rssi: Some(-40),
    }];
    add(
        &mut found,
        Found {
            serial: serial(),
            address: Some(Ipv4Addr::new(10, 0, 0, 5)),
            rssi: None,
        },
    );
    assert_eq!(
        found,
        vec![Found {
            serial: serial(),
            address: Some(Ipv4Addr::new(10, 0, 0, 5)),
            rssi: Some(-40)
        }]
    );
    add(
        &mut found,
        Found {
            serial: serial(),
            address: None,
            rssi: Some(-30),
        },
    );
    assert_eq!(found[0].rssi, Some(-30));
    assert_eq!(
        found[0].address,
        Some(Ipv4Addr::new(10, 0, 0, 5)),
        "an address is kept"
    );
    add(
        &mut found,
        Found {
            serial: serial(),
            address: None,
            rssi: Some(-90),
        },
    );
    assert_eq!(found[0].rssi, Some(-30), "the strongest signal is kept");
    let mut fresh = vec![Found {
        serial: serial(),
        address: None,
        rssi: None,
    }];
    add(
        &mut fresh,
        Found {
            serial: serial(),
            address: None,
            rssi: Some(-50),
        },
    );
    assert_eq!(fresh[0].rssi, Some(-50));
    add(
        &mut found,
        Found {
            serial: "F9876543210".into(),
            address: None,
            rssi: None,
        },
    );
    assert_eq!(found.len(), 2);
}

#[test]
fn the_neighbours_are_the_rest_of_the_slash_24() {
    let own = Ipv4Addr::new(192, 168, 1, 102);
    let all: Vec<_> = neighbours(own).collect();
    assert_eq!(all.len(), 253);
    assert_eq!(all[0], Ipv4Addr::new(192, 168, 1, 1));
    assert_eq!(all[252], Ipv4Addr::new(192, 168, 1, 254));
    assert!(!all.contains(&own));
}

/// A battery that takes the command and never answers: the socket's read
/// timeout ends the wait, as `WouldBlock` (lwIP) or `TimedOut`.
struct Silent(std::io::ErrorKind);

impl std::io::Write for Silent {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Silent {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(self.0.into())
    }
}

#[test]
fn silence_is_said_as_silence() {
    use std::io::ErrorKind;
    for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
        assert_eq!(
            ask(&mut Silent(kind), REAL).unwrap_err(),
            "батарея не відповіла вчасно"
        );
    }
    assert_ne!(
        ask(&mut Silent(ErrorKind::ConnectionReset), REAL).unwrap_err(),
        "батарея не відповіла вчасно"
    );
}

/// A module that answers a byte at a time, each read within the socket's
/// timeout: only a limit on the whole answer ends the wait.
struct Trickle(Vec<u8>);

impl std::io::Write for Trickle {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Trickle {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(std::time::Duration::from_millis(2));
        if self.0.is_empty() {
            return Ok(0);
        }
        into[0] = self.0.remove(0);
        Ok(1)
    }
}

#[test]
fn a_trickling_answer_ends_in_time() {
    use std::time::Duration;
    let answer = BASIC_ANSWER.to_vec();
    assert_eq!(
        ask_within(&mut Trickle(answer.clone()), BASIC, Duration::ZERO).unwrap_err(),
        "батарея не відповіла вчасно"
    );
    assert_eq!(
        ask_within(&mut Trickle(answer), BASIC, Duration::from_secs(5)).unwrap(),
        BASIC_ANSWER
    );
}
