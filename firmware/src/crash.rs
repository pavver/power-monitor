//! What the last crash was, kept across the restart it causes.
//!
//! A device far away crashes with no one watching its serial port, and the
//! restart erases everything but the reset reason. ESP-IDF's panic handler
//! is wrapped (`--wrap=esp_panic_handler`, see build.rs): before it prints
//! and restarts, the wrapper writes the reason, an abort's details (a stack
//! overflow, memory run out), the task, the free heap, the uptime and the
//! return addresses into RTC memory, which a restart keeps. The next start
//! takes the record and `/api/system` shows it; the addresses name the code
//! through the build's ELF (`xtensa-esp32-elf-addr2line -e power-monitor`).

use std::ffi::{c_char, CStr};
use std::sync::OnceLock;

use esp_idf_svc::sys::{
    esp_backtrace_frame_t, esp_backtrace_get_next_frame, esp_timer_get_time,
    heap_caps_get_free_size, pcTaskGetName, XtExcFrame, MALLOC_CAP_8BIT,
};
use serde_json::{json, Value};

const MAGIC: u32 = 0x4352_4153; // "CRAS"
const FRAMES: usize = 12;

#[repr(C)]
struct Record {
    magic: u32,
    uptime_s: u32,
    free_heap: u32,
    task: [u8; 16],
    reason: [u8; 48],
    details: [u8; 112],
    pcs: [u32; FRAMES],
}

/// Not cleared at start-up: survives a restart, not a power cut.
#[link_section = ".rtc_noinit.crash"]
static mut RECORD: Record = Record {
    magic: 0,
    uptime_s: 0,
    free_heap: 0,
    task: [0; 16],
    reason: [0; 48],
    details: [0; 112],
    pcs: [0; FRAMES],
};

/// panic_info_t (esp_private/panic_internal.h, ESP-IDF 5.5): the fields read.
#[repr(C)]
struct PanicInfo {
    core: i32,
    exception: i32,
    reason: *const c_char,
    description: *const c_char,
    details: *const (),
    state: *const (),
    addr: *const (),
    frame: *const XtExcFrame,
}

extern "C" {
    fn __real_esp_panic_handler(info: *mut PanicInfo);
    /// Set by esp_system_abort: a stack overflow, an abort's message.
    static g_panic_abort_details: *const c_char;
}

/// ESP-IDF's panic handler, with the record written first.
#[no_mangle]
unsafe extern "C" fn __wrap_esp_panic_handler(info: *mut PanicInfo) {
    // SAFETY: called once per panic, on the crashed core, with the other
    // stopped; `info` is ESP-IDF's, filled by the port's handler.
    unsafe {
        let record = &mut *std::ptr::addr_of_mut!(RECORD);
        record.magic = 0;
        // Seconds: milliseconds in 32 bits wrap after 49 days.
        record.uptime_s = (esp_timer_get_time() / 1_000_000) as u32;
        record.free_heap = heap_caps_get_free_size(MALLOC_CAP_8BIT) as u32;
        copy(&mut record.task, pcTaskGetName(std::ptr::null_mut()));
        let reason = if (*info).reason.is_null() {
            (*info).description
        } else {
            (*info).reason
        };
        copy(&mut record.reason, reason);
        copy(&mut record.details, g_panic_abort_details);
        record.pcs = [0; FRAMES];
        if let Some(exc) = (*info).frame.as_ref() {
            let mut frame = esp_backtrace_frame_t {
                pc: exc.pc as u32,
                sp: exc.a1 as u32,
                next_pc: exc.a0 as u32,
                exc_frame: (*info).frame.cast(),
            };
            for pc in record.pcs.iter_mut() {
                *pc = stack_pc(frame.pc);
                if frame.next_pc == 0 || !esp_backtrace_get_next_frame(&mut frame) {
                    break;
                }
            }
        }
        record.magic = MAGIC;
        __real_esp_panic_handler(info);
    }
}

/// The calling instruction of a return address (esp_cpu_process_stack_pc).
fn stack_pc(pc: u32) -> u32 {
    let pc = if pc & 0x8000_0000 != 0 {
        (pc & 0x3fff_ffff) | 0x4000_0000
    } else {
        pc
    };
    pc.saturating_sub(3)
}

/// Copies a C string, cut to fit and always ended by a zero.
unsafe fn copy(to: &mut [u8], from: *const c_char) {
    to.fill(0);
    if from.is_null() {
        return;
    }
    let room = to.len() - 1;
    for (i, slot) in to.iter_mut().take(room).enumerate() {
        // SAFETY: read up to the string's zero, which ends the loop.
        let byte = unsafe { *from.add(i) };
        if byte == 0 {
            break;
        }
        *slot = byte;
    }
}

static LAST: OnceLock<Option<Value>> = OnceLock::new();

/// Takes the record of the crash before this start, if there was one;
/// called first thing in `main`. Later calls see the same.
pub fn take() -> Option<&'static Value> {
    LAST.get_or_init(|| {
        // SAFETY: before any other thread; the panic handler is the only
        // other writer, and it ends in a restart.
        let record = unsafe { &mut *std::ptr::addr_of_mut!(RECORD) };
        if record.magic != MAGIC {
            return None;
        }
        record.magic = 0;
        let text = |bytes: &[u8]| {
            CStr::from_bytes_until_nul(bytes)
                .map(|text| text.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let pcs: Vec<String> = record
            .pcs
            .iter()
            .take_while(|pc| **pc != 0)
            .map(|pc| format!("0x{pc:08x}"))
            .collect();
        Some(json!({
            "uptime_s": record.uptime_s,
            "free_heap": record.free_heap,
            "task": text(&record.task),
            "reason": text(&record.reason),
            "details": text(&record.details),
            "backtrace": pcs.join(" "),
        }))
    })
    .as_ref()
}
