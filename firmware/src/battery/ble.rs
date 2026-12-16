//! Bluetooth LE for the BMS drivers that use it: the search, telling which
//! BMS a device is (power_core::bms), and the link's time limits.

use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use esp32_nimble::utilities::BleUuid;
use esp32_nimble::{BLEAddress, BLEAddressType, BLEClient, BLEDevice, BLEScan};
use esp_idf_svc::timer::EspTaskTimerService;
use power_core::bms::{self, Found, Kind};
#[cfg(bms)]
use power_core::settings::Battery;

const SCAN_MS: i32 = 5_000;
/// The search ends itself after `SCAN_MS`; past this it is stopped here.
const SCAN_LIMIT: Duration = Duration::from_millis(SCAN_MS as u64 + 3_000);
/// How long the stack may take to let go of a link.
const RELEASE: Duration = Duration::from_secs(5);
/// Connecting and asking in every protocol, for one device.
const IDENTIFY: Duration = Duration::from_secs(20);
/// A BMS answers a request within about a second.
const REPLY: Duration = Duration::from_millis(2_500);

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

/// `work`, unless `limit` runs out first.
pub async fn within<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    let mut timer = EspTaskTimerService::new()
        .and_then(|service| service.timer_async())
        .ok()?;
    let mut work = pin!(work);
    let mut alarm = pin!(timer.after(limit));
    poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Ready(value) => Poll::Ready(Some(value)),
        Poll::Pending => alarm.as_mut().poll(cx).map(|_| None),
    })
    .await
}

/// Ends the link, or the attempt at one, and waits until the stack has let
/// go of it: connecting again before that fails, and the stack calls back
/// into the client until then. `false`: it still holds the link, so it may
/// still call into the client — which must then stay where it is, for good.
pub fn disconnect(client: &mut BLEClient) -> bool {
    if client.connected() {
        let _ = client.disconnect();
    } else {
        // SAFETY: NimBLE takes its own lock; without an attempt it only
        // returns an error.
        unsafe { esp_idf_svc::sys::ble_gap_conn_cancel() };
    }
    let deadline = Instant::now() + RELEASE;
    loop {
        // SAFETY: only reads whether a connect procedure is under way.
        let held = client.connected() || unsafe { esp_idf_svc::sys::ble_gap_conn_active() } != 0;
        if !held {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Connects to the saved `battery`.
#[cfg(bms)]
pub async fn connect(client: &mut BLEClient, battery: &Battery) -> Result<(), String> {
    let kind = if battery.random {
        BLEAddressType::Random
    } else {
        BLEAddressType::Public
    };
    let address = BLEAddress::from_be_bytes(battery.address, kind);
    client
        .connect(&address)
        .await
        .map_err(|e| format!("не вдалося з'єднатися ({e:?})"))
}

pub fn uuid16(uuid: u16) -> BleUuid {
    BleUuid::from_uuid16(uuid)
}

/// Looks for devices nearby for `SCAN_MS`. A search the stack does not end
/// in time is stopped here; one that will not stop either means Bluetooth
/// is stuck: `stuck` is called (it restarts the device) and this never
/// returns, so the search the stack may still write into stays where it is.
pub async fn scan(stuck: impl FnOnce()) -> Vec<Found> {
    let device = BLEDevice::take();
    let mut heard = Vec::new();
    {
        let mut scanner = BLEScan::new();
        let mut search = pin!(scanner
            .active_scan(true)
            .start(device, SCAN_MS, |seen, data| {
                let address = seen.addr();
                let name = data.name().map(|n| n.to_string()).unwrap_or_default();
                heard.push(Found {
                    kind: Kind::by_name(&name),
                    name,
                    address: address.to_string().to_uppercase(),
                    random: matches!(
                        address.addr_type(),
                        BLEAddressType::Random | BLEAddressType::RandomID
                    ),
                    rssi: seen.rssi(),
                    service: data.is_advertising_service(&uuid16(bms::SERVICE)),
                    confirmed: false,
                });
                None::<()>
            }));
        match within(SCAN_LIMIT, search.as_mut()).await {
            Some(Ok(_)) => {}
            Some(Err(error)) => log::warn!("bms scan: {error:?}"),
            None if stop_search() => {
                log::warn!("bms scan: not ended in time, stopped");
                // A report already being handed over finishes first.
                thread::sleep(Duration::from_millis(100));
            }
            None => {
                log::error!("bms scan: stuck, restarting");
                stuck();
                loop {
                    thread::sleep(Duration::from_secs(60));
                }
            }
        }
    }
    bms::candidates(heard)
}

/// Ends a search the stack did not end itself; `false`: it would not stop.
fn stop_search() -> bool {
    // SAFETY: NimBLE takes its own lock; without a search it only says so.
    let rc = unsafe { esp_idf_svc::sys::ble_gap_disc_cancel() };
    rc == 0 || rc == esp_idf_svc::sys::BLE_HS_EALREADY as i32
}

/// Asks the likely BMS among `found` (the first `ASKED_AT_MOST`) which
/// they are, while `go_on` says so; the ones that answer get their kind
/// confirmed.
pub async fn identify_likely(found: &mut [Found], go_on: impl Fn() -> bool) {
    for device in found
        .iter_mut()
        .filter(|f| f.likely())
        .take(bms::ASKED_AT_MOST)
    {
        if !go_on() {
            return;
        }
        if let Some(kind) = identify(device).await {
            device.kind = Some(kind);
            device.confirmed = true;
        }
    }
}

/// Which known BMS `found` is: the protocol it answers. `None`: none did,
/// or it could not be reached.
async fn identify(found: &Found) -> Option<Kind> {
    // On the heap: the stack calls back into it by address.
    let mut client = Box::new(BLEDevice::take().new_client());
    let kind = within(IDENTIFY, ask(&mut client, found)).await;
    if !disconnect(&mut client) {
        log::warn!("bms identify: the stack still holds the link, its client is kept");
        Box::leak(client);
    }
    match kind {
        Some(Ok(kind)) => kind,
        Some(Err(error)) => {
            log::info!("bms identify {}: {error}", found.address);
            None
        }
        None => None,
    }
}

async fn ask(client: &mut BLEClient, found: &Found) -> Result<Option<Kind>, String> {
    let kind = if found.random {
        BLEAddressType::Random
    } else {
        BLEAddressType::Public
    };
    let address = BLEAddress::from_str(&found.address, kind).ok_or("адреса не читається")?;
    client
        .connect(&address)
        .await
        .map_err(|e| format!("не вдалося з'єднатися ({e:?})"))?;
    let received = listen(client).await?;
    for kind in bms::ask_order(found) {
        received.lock().unwrap().clear();
        write(client, &kind.probe()).await?;
        thread::sleep(REPLY);
        if kind.answers(&received.lock().unwrap()) {
            return Ok(Some(kind));
        }
    }
    Ok(None)
}

/// Subscribes to FFE1 and returns where its bytes gather.
pub async fn listen(client: &mut BLEClient) -> Result<Arc<Mutex<Vec<u8>>>, String> {
    let received = Arc::new(Mutex::new(Vec::new()));
    let service = client
        .get_service(uuid16(bms::SERVICE))
        .await
        .map_err(|_| "немає сервісу FFE0")?;
    let notifier = service
        .get_characteristics()
        .await
        .map_err(|e| format!("{e:?}"))?
        .find(|c| c.uuid() == uuid16(bms::CHARACTERISTIC) && c.can_notify())
        .ok_or("не надсилає даних")?;
    let sink = received.clone();
    notifier
        .on_notify(move |chunk| {
            let mut bytes = sink.lock().unwrap();
            // A status frame is a few hundred bytes; more is a stream.
            if bytes.len() < 1_024 {
                bytes.extend_from_slice(chunk);
            }
        })
        .subscribe_notify(true)
        .await
        .map_err(|e| format!("підписка не вдалася ({e:?})"))?;
    Ok(received)
}

/// Writes `bytes` to FFE1 without a reply, as BMS modules take requests.
pub async fn write(client: &mut BLEClient, bytes: &[u8]) -> Result<(), String> {
    let service = client
        .get_service(uuid16(bms::SERVICE))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let writer = service
        .get_characteristics()
        .await
        .map_err(|e| format!("{e:?}"))?
        .find(|c| {
            c.uuid() == uuid16(bms::CHARACTERISTIC) && (c.can_write_no_response() || c.can_write())
        })
        .ok_or("не приймає запитів")?;
    writer
        .write_value(bytes, false)
        .await
        .map_err(|e| format!("запит не надіслано ({e:?})"))
}
