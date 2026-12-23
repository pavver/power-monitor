# firmware

The ESP32 firmware. Its logic lives in power-core; here are the drivers, threads and esp-idf glue.

- `src/` - the firmware's modules
- `ui/` - the device page (index.html), its font and its headless checks
- `build.rs` - the build: features against power-core's catalog, the page, the preset, embuild
- `check-stack-args.py` - fails when a function reads its stack-passed arguments the miscompiled way
- `restart-image.py` - makes a tiny ESP32 app image that only restarts back to the firmware
