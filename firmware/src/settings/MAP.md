# firmware/src/settings

The saved settings' parts; each has one writer.

- `mod.rs` - saved settings: NVS plus an in-memory copy, one writer per part
- `bms.rs` - the JK BMS chosen on the page or built in
- `built_in.rs` - what the build put into the image for new devices
- `felicity.rs` - the Felicity battery chosen and where it was last found
- `inverter.rs` - the inverter's energy kept across restarts
- `remote.rs` - remote support's settings: on or off, the server, the secret
- `texts.rs` - NVS storage for templates, automations and status policies
- `wire.rs` - what an automatic build found on a serial line
