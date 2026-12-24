# power-core/src/remote

Remote support: the device calls the owner's server, never the other way round.

- `mod.rs` - the server, identity, check-in form and answers, relayed requests
- `schedule.rs` - when to call: check-ins, session phases, the silence restart
- `wifi_trial.rs` - a Wi-Fi change over remote support, kept only once the server is reached
