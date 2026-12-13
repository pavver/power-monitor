//! Over-the-air updates: writing an uploaded image to the idle slot, and
//! confirming a freshly booted image so the bootloader does not roll it back.

use core::ffi::CStr;
use std::thread;
use std::time::Duration;

use embedded_svc::io::Read;
use embedded_svc::ota::SlotState;
use esp_idf_svc::ota::EspOta;

use esp_idf_svc::sys::{
    esp_app_get_description, esp_ota_get_next_update_partition, esp_ota_get_running_partition,
};
use power_core::api::Firmware;
use power_core::ota::{check_image, ImageInfo, HEADER_LEN};
use power_core::probation::{verdict, Health, Verdict};

use crate::status::now_ms;

/// The running image, read from its own description: the OTA slot API
/// keeps the version in 24 bytes and fails on a longer one (a "-dirty"
/// build), leaving the device unable to say what it runs.
pub fn running() -> Firmware {
    // SAFETY: both return pointers to data that lives as long as the image.
    let (desc, partition) = unsafe {
        (
            &*esp_app_get_description(),
            esp_ota_get_running_partition().as_ref(),
        )
    };
    let text = |chars: &[core::ffi::c_char]| {
        // SAFETY: the fields are NUL-terminated C strings within their arrays.
        unsafe { CStr::from_ptr(chars.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    Firmware {
        version: text(&desc.version),
        built: format!("{} {}", text(&desc.date), text(&desc.time)),
        slot: partition.map(|p| text(&p.label)).unwrap_or_default(),
    }
}

/// With rollback enabled a freshly updated image boots on probation (see
/// power_core::probation): it is kept once `health` shows the device can
/// still be reached, else the one before it comes back. An image that is
/// not on probation is left alone.
pub fn probation(health: impl Fn() -> Health + Send + 'static) -> anyhow::Result<()> {
    let on_probation = EspOta::new()
        .and_then(|ota| ota.get_running_slot())
        .is_ok_and(|slot| slot.state == SlotState::Unverified);
    if on_probation {
        let started_ms = now_ms();
        crate::tasks::spawn("probation", 3 * 1024, move || loop {
            match verdict(health(), now_ms().saturating_sub(started_ms)) {
                Verdict::Keep => return confirm(),
                Verdict::RollBack => return roll_back(),
                Verdict::Wait => thread::sleep(CHECK_EVERY),
            }
        })?;
    }
    Ok(())
}

const CHECK_EVERY: Duration = Duration::from_secs(5);

fn confirm() {
    if let Err(error) = EspOta::new().and_then(|mut ota| ota.mark_running_slot_valid()) {
        log::warn!("ota confirm: {error}");
    }
}

/// Restarts into the image before this one; returns only when there is none
/// to go back to, and then keeps this one.
fn roll_back() {
    log::error!("the new image could not show it is reachable: rolling back");
    if let Ok(mut ota) = EspOta::new() {
        let error = ota.mark_running_slot_invalid_and_reboot();
        log::warn!("ota roll back: {error}");
    }
    confirm();
}

/// Streams an image of `size` bytes from `body` into the idle slot and makes
/// it the boot slot. Nothing changes unless the whole image is written and valid.
pub fn update<R: Read>(body: &mut R, size: usize) -> Result<ImageInfo, String> {
    let mut header = [0u8; HEADER_LEN];
    let header_len = HEADER_LEN.min(size);
    body.read_exact(&mut header[..header_len])
        .map_err(|_| "Завантаження перервалося.")?;
    let info =
        check_image(&header[..header_len], size, idle_slot_size()?).map_err(|e| e.to_string())?;

    let mut ota = EspOta::new().map_err(|e| format!("OTA недоступне: {e}"))?;
    let mut update = ota
        .initiate_update_with_known_size(size)
        .map_err(|e| format!("Не вдалося підготувати слот: {e}"))?;
    update
        .write(&header)
        .map_err(|e| format!("Помилка запису: {e}"))?;
    // Small pieces: the image goes to flash as it comes, never whole in memory.
    let mut chunk = vec![0u8; 1024];
    let mut written = HEADER_LEN;
    while written < size {
        let len = chunk.len().min(size - written);
        body.read_exact(&mut chunk[..len])
            .map_err(|_| "Завантаження перервалося.")?;
        update
            .write(&chunk[..len])
            .map_err(|e| format!("Помилка запису: {e}"))?;
        written += len;
    }
    // Verifies the image checksum, then switches the boot slot.
    update
        .complete()
        .map_err(|e| format!("Прошивка пошкоджена: {e}"))?;
    log::info!("ota: {} written, restarting", info.version);
    Ok(info)
}

fn idle_slot_size() -> Result<usize, String> {
    // SAFETY: a null argument asks ESP-IDF for the slot after the running one;
    // the returned partition entry is static.
    let partition = unsafe { esp_ota_get_next_update_partition(std::ptr::null()) };
    // SAFETY: non-null pointers from ESP-IDF point at the static partition table.
    unsafe { partition.as_ref() }
        .map(|p| p.size as usize)
        .ok_or_else(|| {
            "Немає другого OTA-слота — прошийте пристрій через USB з partitions.csv.".to_string()
        })
}
