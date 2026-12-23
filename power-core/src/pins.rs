//! Which ESP32 pins the board wires: the two optocouplers (mains 1 and 2)
//! and the battery divider. Chosen when the firmware is built
//! (`PIN_MAINS1`, `PIN_MAINS2`, `PIN_BATTERY`, all three or none); the
//! firmware's build script checks them here and picks the pins' types.

/// The build variables, in the order the build lists them.
pub const VARIABLES: [&str; 3] = ["PIN_MAINS1", "PIN_MAINS2", "PIN_BATTERY"];

/// Pins an optocoupler may pull low: inputs on the WROOM-32 module, without
/// the flash (6–11), the console (1, 3) and the straps that a pulled-up
/// line would break the boot with (0: download mode, 12: 1.8 V flash).
const INPUTS: [u8; 22] = [
    2, 4, 5, 13, 14, 15, 16, 17, 18, 19, 21, 22, 23, 25, 26, 27, 32, 33, 34, 35, 36, 39,
];

/// The pins of ADC1 on the module and their channels: ADC2 stops working
/// while Wi-Fi is on.
const ADC1: [(u8, u8); 6] = [(36, 0), (39, 3), (32, 4), (33, 5), (34, 6), (35, 7)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pins {
    mains1: u8,
    mains2: u8,
    battery: u8,
}

impl Default for Pins {
    fn default() -> Self {
        Self::BREADBOARD
    }
}

impl Pins {
    /// The breadboard of sheets 2–3, and the KiCad board
    /// (hardware/pcb/power-monitor: module pads 26, 12 and 6), which keeps it.
    pub const BREADBOARD: Self = Self {
        mains1: 4,
        mains2: 27,
        battery: 34,
    };

    /// Three different pins, each able to do its job.
    pub fn new(mains1: u8, mains2: u8, battery: u8) -> Result<Self, String> {
        for (name, pin) in [("PIN_MAINS1", mains1), ("PIN_MAINS2", mains2)] {
            if !INPUTS.contains(&pin) {
                return Err(format!(
                    "{name}: GPIO{pin} не годиться для входу, можна {}",
                    list(&INPUTS)
                ));
            }
        }
        if adc1_channel(battery).is_none() {
            let pins: Vec<u8> = ADC1.iter().map(|&(pin, _)| pin).collect();
            return Err(format!(
                "PIN_BATTERY: GPIO{battery} не має ADC1, можна {}",
                list(&pins)
            ));
        }
        if mains1 == mains2 || mains1 == battery || mains2 == battery {
            return Err("PIN_MAINS1, PIN_MAINS2 і PIN_BATTERY мають бути різними".to_string());
        }
        Ok(Self {
            mains1,
            mains2,
            battery,
        })
    }

    /// The pins a build was given: all three, or none for the breadboard's.
    pub fn built_in(
        mains1: Option<&str>,
        mains2: Option<&str>,
        battery: Option<&str>,
    ) -> Result<Self, String> {
        let given = [mains1, mains2, battery]
            .map(|value| value.map(str::trim).filter(|value| !value.is_empty()));
        match given {
            [None, None, None] => Ok(Self::BREADBOARD),
            [Some(mains1), Some(mains2), Some(battery)] => {
                let pin = |name: &str, value: &str| {
                    value
                        .trim_start_matches("GPIO")
                        .parse::<u8>()
                        .map_err(|_| format!("{name}: номер GPIO, наприклад 13"))
                };
                Self::new(
                    pin("PIN_MAINS1", mains1)?,
                    pin("PIN_MAINS2", mains2)?,
                    pin("PIN_BATTERY", battery)?,
                )
            }
            _ => Err("задайте всі три: PIN_MAINS1, PIN_MAINS2 і PIN_BATTERY".to_string()),
        }
    }

    pub fn mains1(&self) -> u8 {
        self.mains1
    }

    pub fn mains2(&self) -> u8 {
        self.mains2
    }

    pub fn battery(&self) -> u8 {
        self.battery
    }

    /// The variables that build these pins, in `VARIABLES` order.
    pub fn env(&self) -> [(&'static str, String); 3] {
        let [mains1, mains2, battery] = VARIABLES;
        [
            (mains1, self.mains1.to_string()),
            (mains2, self.mains2.to_string()),
            (battery, self.battery.to_string()),
        ]
    }
}

/// The ADC1 channel of `pin`, if it has one.
pub fn adc1_channel(pin: u8) -> Option<u8> {
    ADC1.iter()
        .find(|&&(gpio, _)| gpio == pin)
        .map(|&(_, channel)| channel)
}

fn list(pins: &[u8]) -> String {
    pins.iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_pins_given_is_the_breadboard_and_the_kicad_board_is_valid() {
        assert_eq!(Pins::built_in(None, Some(" "), None), Ok(Pins::BREADBOARD));
        assert_eq!(Pins::default(), Pins::BREADBOARD);
        let other = Pins::new(13, 35, 36).unwrap();
        assert_eq!(
            Pins::built_in(Some("13"), Some("GPIO35"), Some(" 36 ")),
            Ok(other)
        );
        assert_eq!(Pins::new(4, 27, 34), Ok(Pins::BREADBOARD));
        assert_eq!(
            other.env(),
            [
                ("PIN_MAINS1", "13".to_string()),
                ("PIN_MAINS2", "35".to_string()),
                ("PIN_BATTERY", "36".to_string())
            ]
        );
        assert_eq!(
            (other.mains1(), other.mains2(), other.battery()),
            (13, 35, 36)
        );
    }

    #[test]
    fn all_three_or_none() {
        let error = Pins::built_in(Some("13"), None, Some("36")).unwrap_err();
        assert!(error.starts_with("задайте всі три"), "{error}");
        let error = Pins::built_in(Some("x"), Some("35"), Some("36")).unwrap_err();
        assert!(error.starts_with("PIN_MAINS1: номер GPIO"), "{error}");
        assert!(Pins::built_in(Some("13"), Some("35"), Some("-1"))
            .unwrap_err()
            .starts_with("PIN_BATTERY"));
    }

    #[test]
    fn each_pin_must_do_its_job_and_be_its_own() {
        for (mains1, mains2, battery, start) in [
            (0, 27, 34, "PIN_MAINS1: GPIO0"),
            (12, 27, 34, "PIN_MAINS1: GPIO12"),
            (4, 6, 34, "PIN_MAINS2: GPIO6"),
            (4, 1, 34, "PIN_MAINS2: GPIO1"),
            (4, 27, 25, "PIN_BATTERY: GPIO25 не має ADC1"),
            (
                4,
                4,
                34,
                "PIN_MAINS1, PIN_MAINS2 і PIN_BATTERY мають бути різними",
            ),
            (4, 34, 34, "PIN_MAINS1, PIN_MAINS2"),
            (34, 27, 34, "PIN_MAINS1, PIN_MAINS2"),
        ] {
            let error = Pins::new(mains1, mains2, battery).unwrap_err();
            assert!(
                error.starts_with(start),
                "{mains1}/{mains2}/{battery}: {error}"
            );
        }
        assert!(Pins::new(2, 39, 32).is_ok());
    }

    #[test]
    fn a_refused_pin_lists_the_ones_that_fit() {
        assert_eq!(
            Pins::new(4, 27, 25),
            Err("PIN_BATTERY: GPIO25 не має ADC1, можна 36, 39, 32, 33, 34, 35".to_string())
        );
        let error = Pins::new(0, 27, 34).unwrap_err();
        assert!(
            error.ends_with("можна 2, 4, 5, 13, 14, 15, 16, 17, 18, 19, 21, 22, 23, 25, 26, 27, 32, 33, 34, 35, 36, 39"),
            "{error}"
        );
    }

    #[test]
    fn channels_follow_the_chip() {
        assert_eq!(
            [36, 39, 32, 33, 34, 35].map(adc1_channel),
            [0, 3, 4, 5, 6, 7].map(Some)
        );
        assert_eq!(adc1_channel(25), None);
    }
}
