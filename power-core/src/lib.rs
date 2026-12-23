//! Platform-independent logic of the mains power monitor. Everything here runs
//! on the host under `cargo test`; the `firmware` crate only wires it to ESP-IDF.

pub mod adc;
pub mod api;
pub mod auth;
pub mod batteries;
pub mod build;
pub mod chat;
pub mod clock;
pub mod cpu;
pub mod features;
pub mod form;
pub mod ha;
pub mod inverters;
pub mod json;
pub mod liveness;
pub mod ota;
pub mod pins;
pub mod power;
pub mod preset;
pub mod probation;
pub mod relay_key;
pub mod remote;
pub mod reset;
pub mod serial;
pub mod settings;
pub mod setup_ap;
pub mod startup;
pub mod texts;

// The groups' modules keep their paths at the root (`power_core::jk`).
pub use batteries::{ant, battery, bms, felicity, felicity_rs485, jk, jk_pb, pack};
#[cfg(test)]
use batteries::{ant_frames, jk_frames};
pub use chat::{message, outbox, telegram};
pub use inverters::{anenji, days, deye, inverter, inverter_probe, modbus};
pub use setup_ap::{dns, portal, radio};
