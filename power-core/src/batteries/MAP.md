# power-core/src/batteries

Batteries and their BMSes: what a reading is, and each BMS protocol the device speaks.

- `mod.rs` - the group's modules
- `battery.rs` - a battery as any BMS reports it
- `bms.rs` - which BMS a Bluetooth device is
- `pack.rs` - the battery pack without a BMS: chemistry and cell count
- `jk.rs` - the JK BMS over Bluetooth LE (JK02)
- `jk_pb.rs` - a JK-PB BMS on its RS485 parallel bus
- `jk_frames.rs` - recorded JK BMS frames, for the tests
- `ant.rs` - the ANT BMS over Bluetooth LE
- `ant_frames.rs` - recorded ANT BMS frames, for the tests
- `felicity/` - Felicity Solar batteries over Wi-Fi
- `felicity_rs485.rs` - a Felicity battery on its RS485 port
