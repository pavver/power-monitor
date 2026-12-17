use super::*;

/// "AH12345678" as Deye keeps it: two characters a register, the first
/// in the high byte.
fn serial_words() -> [u16; 5] {
    [0x4148, 0x3132, 0x3334, 0x3536, 0x3738]
}

fn deye_answer(kind: u16) -> Vec<u16> {
    let mut words = vec![kind, 1, 0x0102];
    words.extend(serial_words());
    words
}

#[test]
fn a_deye_tells_its_phases_by_its_device_type() {
    assert_eq!(
        deye(&deye_answer(0x0500)),
        Some(Found::Known {
            model: Model::Deye3p,
            serial: Some("AH12345678".into())
        })
    );
    assert_eq!(
        deye(&deye_answer(0x0300)),
        Some(Found::Known {
            model: Model::Deye1p,
            serial: Some("AH12345678".into())
        })
    );
    // High-voltage 3-phase models keep the same map.
    assert_eq!(
        deye(&deye_answer(0x0600)).map(|found| found.model()),
        Some(Some(Model::Deye3p))
    );
}

#[test]
fn a_deye_of_a_kind_without_a_feature_is_named_not_read() {
    assert_eq!(
        deye(&deye_answer(0x0200)),
        Some(Found::Unsupported(
            "Deye, мережевий інвертор (тип 0x0200)".into()
        ))
    );
    assert_eq!(
        deye(&deye_answer(0x0400)),
        Some(Found::Unsupported(
            "Deye, мікроінвертор (тип 0x0400)".into()
        ))
    );
}

/// Another maker's answer to the same registers: not a Deye, ask on.
#[test]
fn an_unknown_device_type_is_not_a_deye() {
    assert_eq!(deye(&deye_answer(0x0000)), None);
    assert_eq!(deye(&deye_answer(0x0700)), None);
    assert_eq!(deye(&[0x0500]), None, "short");
}

#[test]
fn a_serial_number_that_is_not_text_is_left_out() {
    let mut words = deye_answer(0x0500);
    words[3] = 0x00FF;
    assert_eq!(
        deye(&words),
        Some(Found::Known {
            model: Model::Deye3p,
            serial: None
        })
    );
}

#[test]
fn an_anenji_tells_its_model_by_its_protocol_number() {
    let known = |model| {
        Some(Found::Known {
            model,
            serial: None,
        })
    };
    assert_eq!(anenji(&[2]), known(Model::Anenji6k));
    for protocol in 3..=6 {
        assert_eq!(anenji(&[protocol]), known(Model::Anenji11k), "{protocol}");
    }
    assert_eq!(anenji(&[1]), None);
    assert_eq!(anenji(&[7]), None);
    assert_eq!(anenji(&[]), None);
}

#[test]
fn every_model_names_its_feature() {
    let features: Vec<&str> = Model::ALL.iter().map(|m| m.feature()).collect();
    assert_eq!(
        features,
        [
            "inverter-deye-3p",
            "inverter-deye-1p",
            "inverter-anenji-6k",
            "inverter-anenji-11k"
        ]
    );
    for model in Model::ALL {
        assert!(
            crate::features::CATALOG
                .iter()
                .any(|feature| feature.id == model.feature()),
            "{model:?}"
        );
    }
}

#[test]
fn the_questions_are_asked_deye_first() {
    assert_eq!(ASKED, [(0, 8), (184, 1)]);
}

#[test]
fn what_was_found_is_told_with_its_feature() {
    let found = deye(&deye_answer(0x0500)).unwrap();
    assert_eq!(
        found.text(),
        "Deye (3 фази), SN AH12345678 · фіча «inverter-deye-3p»"
    );
    assert_eq!(
        anenji(&[2]).unwrap().text(),
        "Anenji 6,2 кВт · фіча «inverter-anenji-6k»"
    );
    assert_eq!(
        deye(&deye_answer(0x0400)).unwrap().text(),
        "Deye, мікроінвертор (тип 0x0400): прошивка такий не читає"
    );
}

#[test]
fn deye_talks_rs485_and_anenji_rs232() {
    let chips = Model::ALL.map(|model| model.chip().name);
    assert_eq!(chips, ["RS485", "RS485", "RS232", "RS232"]);
}

#[test]
fn a_model_is_kept_by_its_feature_and_knows_its_phases() {
    for model in Model::ALL {
        assert_eq!(Model::of_feature(model.feature()), Some(model));
    }
    assert_eq!(Model::of_feature("inverter-probe"), None);
    assert_eq!(Model::ALL.map(Model::phases), [3, 1, 1, 1]);
}
