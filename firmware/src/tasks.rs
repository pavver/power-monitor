//! Our threads and the stack each task was given: with the fewest bytes
//! never touched (see `system`), the numbers to size the stacks by.
//!
//! Threads are spawned plainly. Naming them through esp-idf-hal's
//! `ThreadSpawnConfiguration` gave a new thread a stack over memory still in
//! use: the main task's locals turned to 0xa5 fill and the device crashed on
//! its first Wi-Fi join. So each thread records its own task here instead.

use std::any::Any;
use std::ffi::CString;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use esp_idf_svc::sys::{self, xTaskGetCurrentTaskHandle, TaskHandle_t};

/// Our running threads: name, task, stack bytes. A thread leaves before its
/// task ends, so no entry outlives its task.
static OURS: Mutex<Vec<(&'static str, Task, usize)>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, PartialEq)]
struct Task(TaskHandle_t);

// SAFETY: a task handle is an address FreeRTOS hands out to any task.
unsafe impl Send for Task {}

/// Spawns `run` on a thread listed as `name` with `stack_size` bytes of stack.
/// A panic that leaves `run` (one `keep_running` did not catch) would end
/// the thread and leave its job undone for good, with the rest of the
/// device going on half alive: it restarts the device instead.
pub fn spawn<T: Send + 'static>(
    name: &'static str,
    stack_size: usize,
    run: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    thread::Builder::new()
        .stack_size(stack_size)
        .spawn(move || {
            let _listed = Listed::new(name, stack_size);
            match panic::catch_unwind(AssertUnwindSafe(run)) {
                Ok(done) => done,
                Err(panic) => abort_after_panic(name, panic.as_ref()),
            }
        })
}

/// The message a panic was raised with, if it was text.
fn panic_text(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)")
}

/// Restarts through ESP-IDF's abort, so the crash record (`crash`) keeps
/// which thread panicked and why.
fn abort_after_panic(name: &str, panic: &(dyn Any + Send)) -> ! {
    abort_with(&format!("panic in {name}: {}", panic_text(panic)))
}

/// Restarts through ESP-IDF's abort, `why` kept in the crash record.
pub fn abort_with(why: &str) -> ! {
    let mut text = why.as_bytes().to_vec();
    text.retain(|&byte| byte != 0);
    // SAFETY: the NUL bytes were taken out just above.
    let details = unsafe { CString::from_vec_unchecked(text) };
    // SAFETY: a NUL-terminated string that lives until the restart.
    unsafe { sys::esp_system_abort(details.as_ptr()) }
}

/// Runs `run` for good: a panic ends only its thread, which would leave
/// that thread's job undone while the rest of the device goes on. After
/// each panic `panicked` hears its message, and `run` starts again a
/// minute later.
#[cfg(any(
    feature = "remote",
    feature = "bms-felicity",
    feature = "bms-probe",
    inverter,
    wired_bms
))]
pub fn keep_running(mut run: impl FnMut(), mut panicked: impl FnMut(&str)) -> ! {
    use std::time::Duration;

    /// Before a thread's work starts again after a panic.
    const AFTER_PANIC: Duration = Duration::from_secs(60);

    loop {
        if let Err(panic) = panic::catch_unwind(AssertUnwindSafe(&mut run)) {
            panicked(panic_text(panic.as_ref()));
        }
        thread::sleep(AFTER_PANIC);
    }
}

/// The current task on the list while this lives.
struct Listed(Task);

impl Listed {
    fn new(name: &'static str, stack_size: usize) -> Self {
        // SAFETY: plain query of the running task.
        let task = Task(unsafe { xTaskGetCurrentTaskHandle() });
        lock().push((name, task, stack_size));
        Self(task)
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        lock().retain(|(_, task, _)| *task != self.0);
    }
}

fn lock() -> std::sync::MutexGuard<'static, Vec<(&'static str, Task, usize)>> {
    OURS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The name and stack bytes of `task`: ours as spawned, ESP-IDF's from its
/// configuration; `None` for a task whose stack the configuration does not
/// set (Wi-Fi, Bluetooth controller). A thread of ours runs as "pthread".
/// The stacks of tasks ESP-IDF starts, as configured.
const SYSTEM_STACKS: &[(&str, u32)] = &[
    ("IDLE0", sys::CONFIG_FREERTOS_IDLE_TASK_STACKSIZE),
    ("IDLE1", sys::CONFIG_FREERTOS_IDLE_TASK_STACKSIZE),
    ("ipc0", sys::CONFIG_ESP_IPC_TASK_STACK_SIZE),
    ("ipc1", sys::CONFIG_ESP_IPC_TASK_STACK_SIZE),
    ("esp_timer", sys::CONFIG_ESP_TIMER_TASK_STACK_SIZE),
    ("sys_evt", sys::CONFIG_ESP_SYSTEM_EVENT_TASK_STACK_SIZE),
    ("tiT", sys::CONFIG_LWIP_TCPIP_TASK_STACK_SIZE),
    ("Tmr Svc", sys::CONFIG_FREERTOS_TIMER_TASK_STACK_DEPTH),
    ("main", sys::CONFIG_ESP_MAIN_TASK_STACK_SIZE),
    #[cfg(feature = "bluetooth")]
    ("nimble_host", sys::CONFIG_BT_NIMBLE_HOST_TASK_STACK_SIZE),
    ("httpd", crate::web::STACK as u32),
    #[cfg(feature = "mqtt")]
    ("mqtt_task", crate::mqtt::STACK as u32),
];

pub fn describe(task: TaskHandle_t, freertos_name: &str) -> (String, Option<usize>) {
    if let Some((name, _, size)) = lock().iter().find(|(_, t, _)| t.0 == task) {
        return (name.to_string(), Some(*size));
    }
    let size = SYSTEM_STACKS
        .iter()
        .find(|(name, _)| *name == freertos_name)
        .map(|&(_, size)| size);
    (freertos_name.to_string(), size.map(|s| s as usize))
}
