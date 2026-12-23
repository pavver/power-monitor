# server/src

The server's modules.

- `main.rs` - the binary: configuration from the environment
- `lib.rs` - the router, the state, devices and their storage
- `admin.rs` - the admin's calls: login, devices, actions
- `assets.rs` - the admin app and static files, built into the binary
- `bans.rs` - the login's shadow ban
- `build.rs` - devices the admin adds and their builds
- `captcha.rs` - the login's proof of work (ALTCHA)
- `device.rs` - calls from devices: check-ins and the session long poll
- `features.rs` - the features a build may have, for the admin's form
- `journal.rs` - a device's journal: the notes its check-ins carried
- `label.rs` - the admin's own name and note for a device
- `relay.rs` - the shared proxy per device: coalesced GETs, cache
- `sessions.rs` - the admin's logins
- `update.rs` - sends a device the image built for it
