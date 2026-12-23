# firmware/src/battery

The BMS drivers; the protocols themselves live in power-core.

- `mod.rs` - the battery's BMS: the one driver of the `bms` group this build has
- `ble.rs` - Bluetooth LE for the BMS drivers: search and telling BMSes apart
- `reader.rs` - a BMS over Bluetooth LE, kept connected while one is saved
- `jk.rs` - the JK BMS's side of the link
- `jk/` - the JK BMS's GATT side through NimBLE
- `ant.rs` - the ANT BMS's side of the link
- `felicity.rs` - a Felicity battery over Wi-Fi
- `felicity_search.rs` - looking for Felicity batteries by their access points
- `probe.rs` - a build whose BMS is not known yet: searches on demand
- `wired.rs` - a BMS wired to the BMS line (UART1), polled
