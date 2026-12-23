# server/admin/src

The admin's modules.

- `main.rs` - the app: login, the devices, a device's panel
- `state.rs` - what the page knows: one `Copy` handle on its signals
- `api.rs` - calls to the server's admin API
- `actions.rs` - what the admin does: log in, act on a device
- `login.rs` - the login screen
- `devices.rs` - the device list and the picked device's panel
- `model.rs` - a device as the server lists it
- `add.rs` - adding a device
- `features.rs` - a build's features: a switch per feature
- `preset.rs` - the settings a build may carry
- `label.rs` - the admin's own name and note for a device
- `journal.rs` - a device's journal
- `panel.rs` - the device's own panel in the iframe
