# Power monitor

An ESP32 device that watches mains power and reports it to Telegram, MQTT and its own page,
with the support server that reaches devices in the field. Each subproject is its own crate.

- `autotext/src/` - text templates, conditions and automations for small devices (no_std-friendly)
- `power-core/` - the firmware's platform-independent logic, tested on the host
- `firmware/` - the ESP32 firmware (esp-idf): drivers, Wi-Fi, web page, remote support
- `server/` - the remote support server and its Leptos admin
- `ui-bundle/` - builds the Operator UI part of the device page
- `hardware/` - schematics and board generators
- `tools/` - agent tools (ub-mode checks)
- `check-paths.sh` - fails when a tracked file names a local path or a path dependency leaves the repo
- `flash.sh` - builds the firmware with a feature list and flashes or sends it
- `measure-features.sh` - measures the flash and memory cost of each feature list on a board
