//! Batteries and their BMSes: what a reading is, and the protocols of the
//! BMSes the device reads, over Bluetooth LE, Wi-Fi or a wire.

pub mod ant;
#[cfg(test)]
pub(crate) mod ant_frames;
pub mod battery;
pub mod bms;
pub mod felicity;
pub mod felicity_rs485;
pub mod jk;
#[cfg(test)]
pub(crate) mod jk_frames;
pub mod jk_pb;
pub mod pack;
