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
