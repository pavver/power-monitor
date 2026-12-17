//! The board's serial lines and the chips on them. Two of the ESP32's
//! UARTs talk to the outside: UART2 to the inverter, UART1 to a wired BMS.
//! Each line has two chips, each on its own pins: the firmware joins the
//! UART to the one it talks through (the ESP32's GPIO matrix routes a
//! UART to any pins), so no jumper picks them.

use crate::pins::Pins;

/// A chip's pins: the UART's TX and RX, and for an RS485 transceiver the
/// pin that turns it to sending (DE and /RE tied together), which the
/// UART raises while it sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    pub name: &'static str,
    pub tx: u8,
    pub rx: u8,
    pub de: Option<u8>,
}

impl Chip {
    pub fn pins(self) -> impl Iterator<Item = u8> {
        [self.tx, self.rx].into_iter().chain(self.de)
    }
}

/// The inverter line's RS485 transceiver (Deye).
pub const INVERTER_RS485: Chip = Chip {
    name: "RS485",
    tx: 17,
    rx: 16,
    de: Some(18),
};

/// The inverter line's RS232 chip, a MAX3232 (Anenji). GPIO39 is an input.
pub const INVERTER_RS232: Chip = Chip {
    name: "RS232",
    tx: 19,
    rx: 39,
    de: None,
};

/// The BMS line's RS485 transceiver (JK-PB, Felicity).
pub const BMS_RS485: Chip = Chip {
    name: "RS485",
    tx: 21,
    rx: 22,
    de: Some(23),
};

/// The BMS line's 3.3 V TTL socket (ANT, the older JK); it gives the BMS
/// 3.3 V too.
pub const BMS_TTL: Chip = Chip {
    name: "TTL",
    tx: 25,
    rx: 26,
    de: None,
};

pub const INVERTER: [Chip; 2] = [INVERTER_RS485, INVERTER_RS232];
pub const BMS: [Chip; 2] = [BMS_RS485, BMS_TTL];

/// Which of the board's input pins `chips` would take: their names and
/// the pin, for the build to stop on.
pub fn clash(pins: &Pins, chips: &[Chip]) -> Option<String> {
    let taken: Vec<u8> = chips.iter().flat_map(|chip| chip.pins()).collect();
    pins.env()
        .into_iter()
        .zip([pins.mains1(), pins.mains2(), pins.battery()])
        .find(|(_, pin)| taken.contains(pin))
        .map(|((name, _), pin)| format!("{name}=GPIO{pin}: ця нога зайнята послідовною лінією"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_chips_share_a_pin_and_the_board_keeps_its_inputs() {
        let all: Vec<u8> = INVERTER.iter().chain(&BMS).flat_map(|c| c.pins()).collect();
        let mut sorted = all.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), all.len(), "{all:?}");
        assert_eq!(all.len(), 10);
        assert_eq!(clash(&Pins::BREADBOARD, &INVERTER), None);
        assert_eq!(clash(&Pins::BREADBOARD, &BMS), None);
    }

    #[test]
    fn an_input_on_a_line_pin_is_named() {
        let pins = Pins::new(4, 27, 39).unwrap();
        assert_eq!(
            clash(&pins, &INVERTER).as_deref(),
            Some("PIN_BATTERY=GPIO39: ця нога зайнята послідовною лінією")
        );
        assert_eq!(clash(&pins, &BMS), None);
        let pins = Pins::new(25, 27, 34).unwrap();
        assert_eq!(
            clash(&pins, &BMS).as_deref(),
            Some("PIN_MAINS1=GPIO25: ця нога зайнята послідовною лінією")
        );
        let pins = Pins::new(4, 18, 34).unwrap();
        assert!(clash(&pins, &INVERTER)
            .unwrap()
            .starts_with("PIN_MAINS2=GPIO18"));
    }
}
