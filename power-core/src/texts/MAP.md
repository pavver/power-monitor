# power-core/src/texts

Templates, automations and live status policies as the device keeps them.

- `mod.rs` - the module root
- `defaults.rs` - the default templates, automations and status
- `error.rs` - error types for templates, automations and status policies
- `library.rs` - the template library and its dependencies
- `list.rs` - changes to the list of automations before it is stored
- `migrate.rs` - brings stored texts up to the current variable names
- `stored.rs` - serialization and validation of what is stored
- `stored/` - tests of stored
- `values.rs` - global template values
- `view.rs` - how the panel sees an automation
