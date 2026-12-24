use super::*;

/// The specification's example request: unit 1, holding registers 0..10.
#[test]
fn a_request_is_framed_with_its_crc_low_byte_first() {
    assert_eq!(
        read_holding(1, 0, 10),
        [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD]
    );
    assert_eq!(
        read_holding(1, 587, 4)[..6],
        [0x01, 0x03, 0x02, 0x4B, 0x00, 0x04]
    );
}

#[test]
fn a_frame_with_its_crc_checks_to_zero() {
    let frame = read_holding(7, 600, 25);
    assert_eq!(crc(&frame), 0);
    assert_ne!(crc(&frame[..7]), 0);
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut frame = body.to_vec();
    frame.extend_from_slice(&crc(body).to_le_bytes());
    frame
}

#[test]
fn registers_come_back_big_endian() {
    let reply = framed(&[1, 3, 4, 0x14, 0xB8, 0xFF, 0xF6]);
    assert_eq!(registers(1, 2, &reply), Ok(Some(vec![5304, 0xFFF6])));
    let three = framed(&[1, 3, 6, 0, 1, 0, 2, 0, 3]);
    assert_eq!(registers(1, 3, &three), Ok(Some(vec![1, 2, 3])));
}

#[test]
fn a_partial_reply_asks_for_more() {
    let reply = framed(&[1, 3, 4, 0x14, 0xB8, 0xFF, 0xF6]);
    for cut in 0..reply.len() {
        assert_eq!(registers(1, 2, &reply[..cut]), Ok(None), "cut at {cut}");
    }
}

#[test]
fn a_damaged_reply_is_refused() {
    let mut reply = framed(&[1, 3, 4, 0x14, 0xB8, 0xFF, 0xF6]);
    reply[4] ^= 1;
    assert_eq!(registers(1, 2, &reply), Err(Error::Crc));
}

#[test]
fn an_exception_says_its_code() {
    let reply = framed(&[1, 0x83, 2]);
    assert_eq!(registers(1, 2, &reply), Err(Error::Exception(2)));
    assert_eq!(registers(1, 2, &reply[..4]), Ok(None));
}

#[test]
fn a_reply_from_another_unit_or_of_another_size_is_refused() {
    assert_eq!(
        registers(2, 2, &framed(&[1, 3, 4, 0, 1, 0, 2])),
        Err(Error::Unexpected)
    );
    assert_eq!(
        registers(1, 1, &framed(&[1, 3, 4, 0, 1, 0, 2])),
        Err(Error::Unexpected)
    );
    assert_eq!(
        registers(1, 2, &framed(&[1, 4, 4, 0, 1, 0, 2])),
        Err(Error::Unexpected)
    );
}

#[test]
fn errors_say_what_went_wrong() {
    assert!(Error::Exception(2).to_string().contains("2"));
    assert_ne!(Error::Crc.to_string(), Error::Unexpected.to_string());
}

#[test]
fn a_write_of_registers_is_laid_out_as_jk_pb_hears_it() {
    // Vectors JK-PB packs answer (txubelaxu/esphome-jk-bms scripts/script_crc.py).
    let hex = |bytes: Vec<u8>| {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        hex(write_registers(1, 0x1620, &[0])),
        "01 10 16 20 00 01 02 00 00 D6 F1"
    );
    assert_eq!(
        hex(write_registers(2, 0x1620, &[0])),
        "02 10 16 20 00 01 02 00 00 C2 01"
    );
    assert_eq!(
        hex(write_registers(15, 0x1620, &[0])),
        "0F 10 16 20 00 01 02 00 00 9A 91"
    );
    assert_eq!(
        hex(write_registers(1, 0x161C, &[0])),
        "01 10 16 1C 00 01 02 00 00 D3 CD"
    );
    assert_eq!(
        hex(write_registers(1, 0x0010, &[0x1234, 0xABCD])),
        format!("01 10 00 10 00 02 04 12 34 AB CD {}", {
            let c = crc(&[1, 0x10, 0, 0x10, 0, 2, 4, 0x12, 0x34, 0xAB, 0xCD]).to_le_bytes();
            format!("{:02X} {:02X}", c[0], c[1])
        })
    );
}

#[test]
fn a_line_glitch_before_the_reply_is_passed_over() {
    // RS485 lines often show a 0x00 or 0xFF as the driver turns round: no
    // unit has that address (1..=247), so it starts no reply.
    let reply = framed(&[1, 3, 4, 0x14, 0xB8, 0xFF, 0xF6]);
    for glitch in [[0x00].as_slice(), &[0xFF], &[0xF8], &[0x00, 0xFF]] {
        let mut line = glitch.to_vec();
        line.extend_from_slice(&reply);
        assert_eq!(
            registers(1, 2, &line),
            Ok(Some(vec![5304, 0xFFF6])),
            "{glitch:?}"
        );
        assert_eq!(registers(1, 2, &line[..line.len() - 1]), Ok(None));
    }
}
