//! The JK BMS's side of the link (power_core::jk): asked who it is, then
//! for its cell info, which it then streams about once a second.

use std::sync::mpsc::Receiver;

use esp32_nimble::BLEClient;
use power_core::battery::{DeviceInfo, Reading};
use power_core::jk::{self, Frame, Layout, Request};
use power_core::settings::Battery;

use super::ble::within;
use super::reader::{Driver, ANSWER};

mod gatt;
use gatt::{command, open, wait_for};

pub struct Jk;

pub struct Link {
    frames: Receiver<Frame>,
    layout: Layout,
}

impl Driver for Jk {
    type Link = Link;

    async fn open(
        client: &mut BLEClient,
        battery: &Battery,
    ) -> Result<(Link, Option<DeviceInfo>), String> {
        let (frames, device) = open(client, battery).await?;
        let layout = device.layout();
        within(ANSWER, command(client, Request::CellInfo))
            .await
            .ok_or("BMS не прийняла запит")??;
        Ok((Link { frames, layout }, Some(device)))
    }

    async fn next(_: &mut BLEClient, link: &mut Link) -> Result<Option<Reading>, String> {
        Ok(wait_for(&link.frames, |frame| match frame {
            Frame::CellInfo(bytes) => Some(jk::reading(&bytes, link.layout)),
            _ => None,
        }))
    }
}
