# firmware/src/network

Parts of the Wi-Fi thread.

- `mod.rs` - Wi-Fi: one thread owns the driver; the web server sends it commands
- `setup_ap.rs` - the setup access point and the captive portal hints
- `visit.rs` - a short visit to another network and the way back home
- `station.rs` - the station: pointing it at a network, joining, its configuration
