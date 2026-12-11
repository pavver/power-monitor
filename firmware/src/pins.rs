//! The board's pins, chosen when the firmware is built (`PIN_MAINS1`,
//! `PIN_MAINS2`, `PIN_BATTERY`; see `power_core::pins`): build.rs has
//! checked them and written their types.

use esp_idf_svc::hal::{adc, gpio};

include!(concat!(env!("OUT_DIR"), "/pins.rs"));
