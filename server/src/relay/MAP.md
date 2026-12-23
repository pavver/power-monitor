# server/src/relay

The shared proxy between the admin's browser and a device in a session.

- `mod.rs` - a device's link: pending requests, the GET cache, flights, status
- `proxy.rs` - the relay itself: a call to the device, flights, the answer back
