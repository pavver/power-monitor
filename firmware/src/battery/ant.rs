//! The ANT BMS's side of the link (power_core::ant): it answers each status
//! request once, so it is asked about once a second.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use esp32_nimble::BLEClient;
use power_core::ant::{self, Assembler};
use power_core::battery::{DeviceInfo, Reading};
use power_core::settings::Battery;

use super::ble::{connect, listen, write};
use super::reader::{Driver, ANSWER};

/// Between two requests: as often as a JK streams.
const EVERY: Duration = Duration::from_secs(1);

pub struct Ant;

pub struct Link {
    received: Arc<Mutex<Vec<u8>>>,
    assembler: Assembler,
    asked: Option<Instant>,
}

impl Driver for Ant {
    type Link = Link;

    async fn open(
        client: &mut BLEClient,
        battery: &Battery,
    ) -> Result<(Link, Option<DeviceInfo>), String> {
        connect(client, battery).await?;
        let received = listen(client).await?;
        let link = Link {
            received,
            assembler: Assembler::default(),
            asked: None,
        };
        Ok((link, None))
    }

    async fn next(client: &mut BLEClient, link: &mut Link) -> Result<Option<Reading>, String> {
        if let Some(wait) = link.asked.and_then(|at| EVERY.checked_sub(at.elapsed())) {
            thread::sleep(wait);
        }
        link.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        link.asked = Some(Instant::now());
        write(client, &ant::status_request()).await?;
        let deadline = Instant::now() + ANSWER;
        while Instant::now() < deadline {
            let bytes =
                std::mem::take(&mut *link.received.lock().unwrap_or_else(PoisonError::into_inner));
            if let Some(frame) = link.assembler.push(&bytes) {
                return ant::reading(&frame)
                    .map(Some)
                    .ok_or_else(|| "BMS надіслала кадр без даних".to_string());
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err("BMS не відповіла на запит".into())
    }
}
