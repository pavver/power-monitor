# server

The remote support server (axum) and its admin; see README.md.

- `src/` - the server
- `tests/` - the server driven through its router
- `admin/` - the admin, a Leptos app built into the server
- `build.rs` - builds the admin with trunk and embeds it
- `entrypoint.sh` - runs the server and the tunnel in the container
