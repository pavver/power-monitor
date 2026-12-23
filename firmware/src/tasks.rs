//! Our threads and the stack each task was given: with the fewest bytes
//! never touched (see `system`), the numbers to size the stacks by.
//!
//! Threads are spawned plainly. Naming them through esp-idf-hal's
//! `ThreadSpawnConfiguration` gave a new thread a stack over memory still in
//! use: the main task's locals turned to 0xa5 fill and the device crashed on
//! its first Wi-Fi join. So each thread records its own task here instead.

use std::ffi::CString;
use std::io;
use std::panic;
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
pub fn spawn<T: Send + 'static>(
    name: &'static str,
    stack_size: usize,
    run: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    thread::Builder::new()
        .stack_size(stack_size)
        .spawn(move || {
            let _listed = Listed::new(name, stack_size);
            run()
        })
}

/// The target aborts on a panic (panic-strategy abort): the whole device
/// restarts, never just the thread, and the crash record would keep only
/// "abort() was called". This hook aborts first, with the thread and the
/// message, so the record (`crash`) says what went wrong.
pub fn record_panics() {
    panic::set_hook(Box::new(|info| {
        let thread = current_name().unwrap_or("main");
        abort_with(&format!("panic in {thread}: {info}"))
    }));
}

/// Our name for the running thread, if it is one of ours and the list is
/// free (the panic may have struck while it was held).
fn current_name() -> Option<&'static str> {
    // SAFETY: plain query of the running task.
    let task = Task(unsafe { xTaskGetCurrentTaskHandle() });
    let ours = OURS.try_lock().ok()?;
    ours.iter()
        .find(|(_, t, _)| *t == task)
        .map(|(name, _, _)| *name)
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

/// Runs `run` for good: should it return, it starts again a minute later.
/// (A panic restarts the device: see `record_panics`.)
#[cfg(any(
    feature = "remote",
    feature = "bms-felicity",
    feature = "bms-probe",
    inverter,
    wired_bms
))]
pub fn keep_running(mut run: impl FnMut()) -> ! {
    /// Before a thread's work starts again after it returned.
    const AFTER_RETURN: std::time::Duration = std::time::Duration::from_secs(60);

    loop {
        run();
        thread::sleep(AFTER_RETURN);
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
