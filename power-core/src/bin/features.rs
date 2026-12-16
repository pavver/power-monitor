//! What `flash.sh` builds a feature list with, one `NAME=value` a line:
//!
//!   features "telegram,mqtt"   (no argument: every feature, as so far)
//!
//! CARGO_FEATURES for `--features`, ESP_IDF_SDKCONFIG_DEFAULTS for the
//! ESP-IDF build, CARGO_TARGET_DIR (relative to the firmware's folder) and
//! FEATURES, the list as the firmware's build script reads it.

use power_core::features::Set;

fn main() {
    let set = match std::env::args().nth(1) {
        Some(list) => Set::parse(&list),
        None => Ok(Set::full()),
    };
    match set {
        Ok(set) => {
            println!("FEATURES={}", set.list());
            println!("CARGO_FEATURES={}", set.cargo_features().join(","));
            println!("ESP_IDF_SDKCONFIG_DEFAULTS={}", set.sdkconfig().join(";"));
            println!("CARGO_TARGET_DIR={}", set.target_dir());
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
