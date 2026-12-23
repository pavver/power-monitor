# autotext

Text templates, value conditions and automations for small devices; no I/O, no device code.

- `lib.rs` - the crate root and its re-exports
- `template.rs` - the generic text template engine
- `condition.rs` - value conditions in templates (`{name>=3}`, `{!name}`)
- `library.rs` - stored templates called as `{@name}` and the checks on their calls
- `automation.rs` - the automation engine: triggers, cooldowns, what to send
- `status.rs` - the live status message policy for chat updates
