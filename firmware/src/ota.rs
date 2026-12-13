//! Over-the-air updates: writing an uploaded image to the idle slot, and
//! confirming a freshly booted image so the bootloader does not roll it back.

use core::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use embedded_svc::io::Read;
use esp_idf_svc::ota::{EspOta, EspOtaUpdate};

use esp_idf_svc::sys::{
    esp, esp_app_get_description, esp_ota_get_next_update_partition, esp_ota_get_running_partition,
    esp_ota_get_state_partition, esp_ota_img_states_t, esp_ota_img_states_t_ESP_OTA_IMG_NEW,
    esp_ota_img_states_t_ESP_OTA_IMG_PENDING_VERIFY, esp_ota_mark_app_invalid_rollback_and_reboot,
    esp_ota_mark_app_valid_cancel_rollback,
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
///
/// Confirming and rolling back go straight to ESP-IDF, not through
/// `EspOta`: that handle has one owner at a time, and an update arriving
/// at the moment of the verdict took it and left the image unconfirmed.
pub fn probation(health: impl Fn() -> Health + Send + 'static) -> anyhow::Result<()> {
    if on_probation() {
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

/// An image was written in this run; the restart into it is under way.
static WRITTEN: AtomicBool = AtomicBool::new(false);

const WRITTEN_ALREADY: &str = "Нову прошивку вже записано, пристрій перезапускається.";

const ON_PROBATION: &str = "Нова прошивка ще перевіряє, чи пристрій на зв'язку (до 10 хвилин). \
     Оновити можна після цього: зараз у другому слоті лежить попередня, робоча прошивка.";

fn on_probation() -> bool {
    let mut state: esp_ota_img_states_t = 0;
    // SAFETY: the running partition is a static table entry; `state` is ours.
    let read =
        esp!(unsafe { esp_ota_get_state_partition(esp_ota_get_running_partition(), &mut state) });
    read.is_ok()
        && [
            esp_ota_img_states_t_ESP_OTA_IMG_NEW,
            esp_ota_img_states_t_ESP_OTA_IMG_PENDING_VERIFY,
        ]
        .contains(&state)
}

fn confirm() {
    // SAFETY: no arguments; marks the running image valid.
    if let Err(error) = esp!(unsafe { esp_ota_mark_app_valid_cancel_rollback() }) {
        log::warn!("ota confirm: {error}");
    }
}

/// Restarts into the image before this one; returns only when there is none
/// to go back to, and then keeps this one.
fn roll_back() {
    log::error!("the new image could not show it is reachable: rolling back");
    // SAFETY: no arguments; restarts unless there is no image to go back to.
    let error = unsafe { esp_ota_mark_app_invalid_rollback_and_reboot() };
    log::warn!("ota roll back: {error}");
    confirm();
}

/// Streams an image of `size` bytes from `body` into the idle slot and makes
/// it the boot slot. Nothing changes unless the whole image is written and valid.
/// Refused while the running image is on probation: the idle slot holds
/// the image it would roll back to, the only one known to work. Refused
/// too once an image is written, until the restart that starts it: another
/// upload would erase it again. `stand_down` runs once the header passed,
/// before the slot is touched: the services let go of their memory.
pub fn update<R: Read>(
    body: &mut R,
    size: usize,
    stand_down: impl FnOnce(),
) -> Result<ImageInfo, String> {
    may_update()?;
    let mut header = [0u8; HEADER_LEN];
    let info = read_header(body, size, &mut header)?;
    stand_down();

    let mut ota = EspOta::new().map_err(|e| format!("OTA недоступне: {e}"))?;
    let mut update = ota
        .initiate_update_with_known_size(size)
        .map_err(|e| format!("Не вдалося підготувати слот: {e}"))?;
    update
        .write(&header)
        .map_err(|e| format!("Помилка запису: {e}"))?;
    write_rest(body, &mut update, size)?;
    // Verifies the image checksum, then switches the boot slot.
    update
        .complete()
        .map_err(|e| format!("Прошивка пошкоджена: {e}"))?;
    WRITTEN.store(true, Ordering::SeqCst);
    log::info!("ota: {} written, restarting", info.version);
    Ok(info)
}

/// Writes the image after its header to the slot a flash sector at a time:
/// it goes to flash as it comes, never whole in memory.
fn write_rest<R: Read>(body: &mut R, update: &mut EspOtaUpdate, size: usize) -> Result<(), String> {
    let mut chunk = vec![0u8; 4096];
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
    Ok(())
}

/// Reads the image's first bytes into `header` and checks them before the
/// slot is touched.
fn read_header<R: Read>(
    body: &mut R,
    size: usize,
    header: &mut [u8; HEADER_LEN],
) -> Result<ImageInfo, String> {
    let header_len = HEADER_LEN.min(size);
    body.read_exact(&mut header[..header_len])
        .map_err(|_| "Завантаження перервалося.")?;
    check_image(&header[..header_len], size, idle_slot_size()?).map_err(|e| e.to_string())
}

/// Why an update cannot be taken now, if it cannot (see `update`).
fn may_update() -> Result<(), &'static str> {
    if on_probation() {
        Err(ON_PROBATION)
    } else if WRITTEN.load(Ordering::SeqCst) {
        Err(WRITTEN_ALREADY)
    } else {
        Ok(())
    }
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
