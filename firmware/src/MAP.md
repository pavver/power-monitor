# firmware/src

The firmware's modules: one thread per job (see tasks.rs), each with its own state and one writer.

- `main.rs` - start-up: the board, the threads, the web server
- `startup.rs` - start-up one step at a time, each with its timeout
- `tasks.rs` - our threads, their stacks, and keeping a thread running after a panic
- `watched.rs` - a driver's state shared between its thread and the page
- `battery.rs` - the battery's BMS: the one driver of the `bms` group this build has
- `battery/` - the BMS drivers: Bluetooth, Wi-Fi, wired
- `inverter.rs` - the inverter driver of the `inverter` group this build has
- `inverter/` - the inverters' register maps
- `inverter_probe.rs` - the `inverter-probe` build: asks which inverter answers
- `inverter_search.rs` - which inverter answers on the inverter line
- `serial.rs` - a serial line: a UART joined to one chip of the board
- `sensor.rs` - samples both optocouplers and hands each window to the detector
- `voltmeter.rs` - the battery voltage through the divider on the ADC pin
- `pins.rs` - the board's pins, chosen at build time
- `network.rs` - Wi-Fi: one thread owns the driver and takes commands
- `network/` - the setup access point and short visits to other networks
- `notifier.rs` - gathers what the device knows each second and drives the outputs
- `notifier/` - the Telegram side of the notifier
- `telegram.rs` - HTTPS calls to the Telegram Bot API, streamed
- `mqtt.rs` - Home Assistant over MQTT, driven from the notifier's tick
- `remote.rs` - remote support: check-ins, sessions, the silence restart
- `remote/` - relayed requests in a remote session
- `settings.rs` - saved settings: NVS plus an in-memory copy, one writer per part
- `settings/` - the settings' parts and their NVS storage
- `status.rs` - live values shown on the page, one writer thread per field
- `web.rs` - the HTTP server: the page, its JSON API, the captive redirect
- `web/` - the JSON API's handlers
- `ota.rs` - over-the-air updates: writing an image and marking it valid
- `clock.rs` - wall-clock time and the local time zone
- `crash.rs` - what the last crash was, kept across the restart
- `system.rs` - the resource monitor behind `/api/system`
