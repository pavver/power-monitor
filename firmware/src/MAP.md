# firmware/src

The firmware's modules: one thread per job (see tasks.rs), each with its own state and one writer.

- `main.rs` - start-up: the board, the threads, the web server
- `startup.rs` - start-up one step at a time, each with its timeout
- `tasks.rs` - our threads, their stacks, and keeping a thread running after a panic
- `watchdog.rs` - restarts a device whose duty stalls, off Wi-Fi a day, or without room for TLS
- `watched.rs` - a driver's state shared between its thread and the page
- `battery/` - the battery's BMS drivers: Bluetooth, Wi-Fi, wired
- `inverter/` - the inverter driver of this build and the register maps
- `inverter_probe.rs` - the `inverter-probe` build: asks which inverter answers
- `inverter_search.rs` - which inverter answers on the inverter line
- `locks.rs` - locks that hand out a poisoned value too
- `serial.rs` - a serial line: a UART joined to one chip of the board
- `sensor.rs` - samples both optocouplers and hands each window to the detector
- `voltmeter.rs` - the battery voltage through the divider on the ADC pin
- `pins.rs` - the board's pins, chosen at build time
- `network/` - Wi-Fi: one thread owns the driver; the setup AP and visits
- `notifier/` - gathers what the device knows each second; Telegram
- `telegram.rs` - HTTPS calls to the Telegram Bot API, streamed
- `mqtt.rs` - Home Assistant over MQTT, driven from the notifier's tick
- `remote/` - remote support: check-ins, sessions, relay, silence restart
- `settings/` - saved settings: NVS plus an in-memory copy, one writer per part
- `status.rs` - live values shown on the page, one writer thread per field
- `web/` - the HTTP server: the page, its JSON API, the captive redirect
- `ota.rs` - over-the-air updates: writing an image and marking it valid
- `clock.rs` - wall-clock time and the local time zone
- `crash.rs` - what the last crash was, kept across the restart
- `system.rs` - the resource monitor behind `/api/system`
