//! Platform-independent logic of the mains power monitor. Everything here runs
//! on the host under `cargo test`; the `firmware` crate only wires it to ESP-IDF.

pub mod adc;
pub mod anenji;
pub mod ant;
#[cfg(test)]
mod ant_frames;
pub mod api;
pub mod auth;
pub mod battery;
pub mod bms;
pub mod build;
pub mod clock;
pub mod cpu;
pub mod days;
pub mod deye;
pub mod dns;
pub mod features;
pub mod felicity;
pub mod felicity_rs485;
pub mod form;
pub mod ha;
pub mod inverter;
pub mod inverter_probe;
pub mod jk;
#[cfg(test)]
mod jk_frames;
pub mod jk_pb;
pub mod json;
pub mod message;
pub mod modbus;
pub mod ota;
pub mod outbox;
pub mod pack;
pub mod pins;
pub mod portal;
pub mod power;
pub mod preset;
pub mod probation;
pub mod radio;
pub mod relay_key;
pub mod remote;
pub mod reset;
pub mod serial;
pub mod settings;
pub mod startup;
pub mod telegram;
pub mod texts;
