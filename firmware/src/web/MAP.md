# firmware/src/web

The page's JSON API.

- `mod.rs` - the HTTP server: the page, its JSON API, the captive redirect
- `routes.rs` - the JSON API, in groups by what the page sets up
- `routes/` - the larger groups of routes
- `mqtt.rs` - the page's side of Home Assistant over MQTT
