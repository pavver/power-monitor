//! A driver's state, shared between its thread and the page.

#[cfg(any(feature = "bms-felicity", feature = "bms-probe", inverter, wired_bms))]
use std::sync::Arc;
use std::sync::{Condvar, Mutex, MutexGuard};

/// A driver's state, and the condition its thread and the page wait on for
/// a change of it.
pub struct Watched<T> {
    state: Mutex<T>,
    pub changed: Condvar,
}

impl<T: Default> Watched<T> {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(T::default()),
            changed: Condvar::new(),
        }
    }
}

impl<T> Watched<T> {
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.state.lock().unwrap()
    }

    /// Changes the state and wakes whoever waits on it.
    pub fn update(&self, change: impl FnOnce(&mut T)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

/// For the drivers that always run a thread: the BMS search, Felicity's
/// and the inverter's.
#[cfg(any(feature = "bms-felicity", feature = "bms-probe", inverter, wired_bms))]
impl<T: Default + Send + 'static> Watched<T> {
    /// A driver's start: its state, and its thread running `work` on it.
    pub fn spawn<D: Clone + Send + 'static>(
        name: &'static str,
        driver: impl FnOnce(Arc<Self>) -> D,
        work: impl FnOnce(D) + Send + 'static,
    ) -> anyhow::Result<D> {
        let driver = driver(Arc::new(Self::new()));
        let worker = driver.clone();
        crate::tasks::spawn(name, 6 * 1024, move || work(worker))?;
        Ok(driver)
    }
}

#[cfg(any(feature = "bms-felicity", feature = "bms-probe"))]
impl<T> Watched<T> {
    /// Asks the driver's thread for a search; the page polls for what it finds.
    pub fn ask_search(&self, ask: impl FnOnce(&mut T)) -> Result<&'static str, String> {
        self.update(ask);
        Ok("scanning")
    }
}
