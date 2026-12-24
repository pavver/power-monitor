# power-core/src

The library's modules: protocols, settings, texts, the page's API shapes. No esp-idf here.
The modules of the group folders keep their paths at the root (`power_core::jk`, see lib.rs).

- `lib.rs` - the crate root and the groups' re-exports
- `adc.rs` - a burst of ADC conversions and whether it is steady
- `api.rs` - what the web page reads: setup stage, live status, networks
- `auth.rs` - the page's optional password, stored as a salted hash
- `batteries/` - batteries and the protocols of their BMSes
- `bin/` - the `features` tool flash.sh builds with
- `build.rs` - what one device's firmware is built with
- `chat/` - Telegram: Bot API shapes, message types, the outbox
- `clock.rs` - wall-clock time and the local time zone
- `cpu.rs` - processor load from FreeRTOS run-time counters
- `features/` - the features a firmware can be built with, and their cost
- `form.rs` - `application/x-www-form-urlencoded` encoding and decoding
- `ha/` - Home Assistant over MQTT: the entities and their states
- `inverters/` - inverters over Modbus RTU and their energy by day
- `json/` - escaping JSON, counting its length, reading it a byte at a time
- `liveness.rs` - when a stuck or long-offline device restarts itself
- `ota.rs` - checks an uploaded firmware image before it is written
- `pins.rs` - which ESP32 pins the board wires
- `power.rs` - mains presence from an unfiltered optocoupler
- `preset.rs` - settings built into one device's firmware
- `probation.rs` - a fresh image on probation and its rollback
- `relay_key.rs` - telling a relayed request from a local one
- `remote/` - remote support: check-ins, sessions, the silence restart
- `reset.rs` - quick power-ons in a row that open the setup network
- `serial.rs` - the board's serial lines and the chips on them
- `settings/` - device settings in independent parts
- `setup_ap/` - the setup access point: channel, captive portal, DNS
- `startup.rs` - the order of start-up and each step's timeout
- `texts/` - templates, automations and status policies as the device stores them
