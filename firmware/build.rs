use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU64;
use std::path::Path;
use std::process::Command;
use std::{env, fs};

use power_core::auth::PasswordHash;
use power_core::features::{Base, Set, CATALOG};
use power_core::pack::Pack;
use power_core::preset::{Preset, VARIABLES};
use power_core::settings::Divider;

/// Set by `sysenv::output` from the ESP-IDF build and read by the
/// `esp_app_desc!` macro, but not declared to the compiler by it.
const ESP_IDF_CFGS: [&str; 10] = [
    "esp_idf_app_build_type_pure_ram_app",
    "esp_idf_app_compile_time_date",
    "esp_idf_app_reproducible_build",
    "esp_idf_idf_target_linux",
    "esp_idf_version_at_least_5_3_2",
    "esp_idf_version_at_least_5_4_0",
    "esp_idf_version_at_least_6_1_0",
    "esp_idf_version_patch_at_least_5_1_7",
    "esp_idf_version_patch_at_least_5_2_3",
    "esp_idf_version_patch_at_least_5_3_2",
];

/// A failure of the build's own steps (writing a file, packing the page).
type Failure = Box<dyn std::error::Error>;

fn main() -> Result<(), Failure> {
    embuild::espidf::sysenv::output();
    // The panic handler records the crash first (src/crash.rs).
    println!("cargo:rustc-link-arg=-Wl,--wrap=esp_panic_handler");
    for cfg in ESP_IDF_CFGS {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
    }
    gzip_page()?;
    stamp_version();
    check_built_in_divider();
    check_built_in_pack();
    mock_mains();
    built_in_mains2();
    check_built_in_identity();
    check_preset();
    let features = check_features();
    board_pins(&features)?;
    check_variables(&features);
    Ok(())
}

/// The Cargo features against power-core's catalog: the picked ones make
/// the set, and its bases and sdkconfig must be exactly those this build
/// has. flash.sh gets all three from power-core's `features` tool; a
/// mismatch means Cargo.toml or .cargo/config.toml went its own way.
fn check_features() -> Set {
    let on = |id: &str| {
        let name = format!("CARGO_FEATURE_{}", id.to_uppercase().replace('-', "_"));
        env::var_os(name).is_some()
    };
    let picked: Vec<&str> = CATALOG.iter().map(|f| f.id).filter(|id| on(id)).collect();
    let set = Set::parse(&picked.join(",")).unwrap_or_else(|error| panic!("{error}"));
    let bases = set.bases();
    for base in Base::ALL {
        if on(base.id()) != bases.contains(&base) {
            panic!(
                "the Cargo feature {} does not match the catalog for {:?}: see Cargo.toml",
                base.id(),
                set.list()
            );
        }
    }
    println!("cargo:rerun-if-env-changed=ESP_IDF_SDKCONFIG_DEFAULTS");
    let sdkconfig = env::var("ESP_IDF_SDKCONFIG_DEFAULTS").unwrap_or_default();
    let wanted = set.sdkconfig().join(";");
    if sdkconfig != wanted {
        panic!(
            "features {:?} need ESP_IDF_SDKCONFIG_DEFAULTS={wanted}, not {sdkconfig:?}: build with flash.sh",
            set.list()
        );
    }
    // The page shows only what the build has.
    println!("cargo:rustc-env=FEATURES={}", set.list());
    // `notifier`: something passes on what the device measures (Home
    // Assistant, Telegram); without it there is no notifier thread.
    println!("cargo::rustc-check-cfg=cfg(notifier)");
    if set.has("mqtt") || set.has("telegram") {
        println!("cargo::rustc-cfg=notifier");
    }
    // `bms`: a driver reads the BMS the owner chooses (one of the group
    // that takes BMS_ADDRESS; not the search-only bms-probe).
    println!("cargo::rustc-check-cfg=cfg(bms)");
    if set.features().any(|f| f.variables.contains(&"BMS_ADDRESS")) {
        println!("cargo::rustc-cfg=bms");
    }
    // `wired_bms`: a BMS of the group is read through the BMS line.
    println!("cargo::rustc-check-cfg=cfg(wired_bms)");
    if set.features().any(|f| {
        f.group == Some(power_core::features::Group::Bms)
            && f.needs.contains(&power_core::features::Base::Uart)
    }) {
        println!("cargo::rustc-cfg=wired_bms");
    }
    // `inverter`: a driver of the `inverter` group reads one.
    println!("cargo::rustc-check-cfg=cfg(inverter)");
    if set
        .features()
        .any(|f| f.group == Some(power_core::features::Group::Inverter))
    {
        println!("cargo::rustc-cfg=inverter");
    }
    set
}

/// A build variable of a feature the build has not stops the build: it
/// would be silently dropped otherwise.
fn check_variables(features: &Set) {
    for name in CATALOG.iter().flat_map(|f| f.variables) {
        println!("cargo:rerun-if-env-changed={name}");
        let given = env::var(name).is_ok_and(|value| !value.is_empty());
        if given {
            if let Err(error) = features.allows(name) {
                panic!("{error}");
            }
        }
    }
}

/// A wrong built-in identity stops the build, not the device's support.
fn check_built_in_identity() {
    let [id, secret] = ["DEVICE_ID", "DEVICE_SECRET"].map(|name| {
        println!("cargo:rerun-if-env-changed={name}");
        env::var(name).ok()
    });
    if let Err(error) = power_core::build::built_in_identity(id.as_deref(), secret.as_deref()) {
        panic!("{error}");
    }
}

/// A wrong preset stops the build. The page password goes in only as its
/// hash (PAGE_PASSWORD_HASH, empty without one), salted afresh each build.
fn check_preset() {
    let vars: Vec<(&str, Option<String>)> = VARIABLES
        .iter()
        .map(|&name| {
            println!("cargo:rerun-if-env-changed={name}");
            (name, env::var(name).ok())
        })
        .collect();
    let preset = Preset::from_vars(|name| {
        vars.iter()
            .find(|(n, _)| *n == name)
            .and_then(|(_, v)| v.as_deref())
    })
    .unwrap_or_else(|error| panic!("{error}"));
    let hash = preset
        .page_password
        .map(|password| PasswordHash::new(&password, salt()).to_stored())
        .unwrap_or_default();
    println!("cargo:rustc-env=PAGE_PASSWORD_HASH={hash}");
}

/// 16 bytes no two builds share: from std's per-process random hash keys.
fn salt() -> [u8; 16] {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    let half = || {
        RandomState::new()
            .hash_one(std::time::SystemTime::now())
            .to_le_bytes()
    };
    let mut salt = [0; 16];
    salt[..8].copy_from_slice(&half());
    salt[8..].copy_from_slice(&half());
    salt
}

/// `MAINS2=1`: the board has input 2 wired, and it is watched until the
/// owner switches it off on the page. Unset or "0": not watched until
/// switched on (an unwired pin would read as "no voltage").
fn built_in_mains2() {
    println!("cargo::rustc-check-cfg=cfg(mains2)");
    println!("cargo:rerun-if-env-changed=MAINS2");
    match env::var("MAINS2").as_deref() {
        Ok("1") => println!("cargo::rustc-cfg=mains2"),
        Ok("0") | Err(_) => {}
        Ok(other) => panic!("MAINS2 is 1 (input 2 wired) or 0, not {other:?}"),
    }
}

/// `MOCK_MAINS=1`: a bare board with no optocoupler; the page sets the
/// mains state (POST /api/mock/mains) so messages can be tried out.
fn mock_mains() {
    println!("cargo::rustc-check-cfg=cfg(mock_mains)");
    println!("cargo:rerun-if-env-changed=MOCK_MAINS");
    if env::var("MOCK_MAINS").is_ok_and(|value| value == "1") {
        println!("cargo::rustc-cfg=mock_mains");
    }
}

/// The board's pins (`PIN_MAINS1`, `PIN_MAINS2`, `PIN_BATTERY`, all three
/// or none for the breadboard's), checked, as the types `src/pins.rs`
/// includes: a pin the board does not have, or one a serial line of the
/// build takes (power_core::serial), stops the build.
fn board_pins(set: &power_core::features::Set) -> Result<(), Failure> {
    use power_core::features::{Base, Group};
    let [mains1, mains2, battery] = power_core::pins::VARIABLES.map(|name| {
        println!("cargo:rerun-if-env-changed={name}");
        env::var(name).ok()
    });
    let pins =
        power_core::pins::Pins::built_in(mains1.as_deref(), mains2.as_deref(), battery.as_deref())
            .unwrap_or_else(|error| panic!("{error}"));
    let channel = power_core::pins::adc1_channel(pins.battery())
        .ok_or_else(|| format!("GPIO{} is not on ADC1", pins.battery()))?;
    let wired = |group| {
        set.features()
            .any(|f| f.group == Some(group) && f.needs.contains(&Base::Uart))
    };
    let lines = [
        (wired(Group::Inverter), power_core::serial::INVERTER),
        (wired(Group::Bms), power_core::serial::BMS),
    ];
    for (_, chips) in lines.iter().filter(|(used, _)| *used) {
        if let Some(error) = power_core::serial::clash(&pins, chips) {
            panic!("{error}");
        }
    }
    let code = format!(
        "pub type Mains1 = gpio::Gpio{m1}<'static>;\n\
         pub type Mains2 = gpio::Gpio{m2}<'static>;\n\
         pub type Battery = gpio::Gpio{b}<'static>;\n\
         pub type BatteryChannel = adc::ADCCH{channel}<adc::ADCU1>;\n\
         pub const MAINS1: u8 = {m1};\n\
         pub const MAINS2: u8 = {m2};\n\
         pub const BATTERY: u8 = {b};\n\
         pub fn take(pins: gpio::Pins) -> (Mains1, Mains2, Battery) {{\n    (pins.gpio{m1}, pins.gpio{m2}, pins.gpio{b})\n}}\n",
        m1 = pins.mains1(),
        m2 = pins.mains2(),
        b = pins.battery(),
    );
    fs::write(Path::new(&env::var("OUT_DIR")?).join("pins.rs"), code)?;
    Ok(())
}

/// A wrong built-in divider stops the build, not the device.
fn check_built_in_divider() {
    let [top, bottom] = ["DIVIDER_TOP_OHM", "DIVIDER_BOTTOM_OHM"].map(|name| {
        println!("cargo:rerun-if-env-changed={name}");
        env::var(name).ok()
    });
    if let Err(error) = Divider::built_in(top.as_deref(), bottom.as_deref()) {
        panic!("{error}");
    }
}

/// A wrong built-in pack stops the build, not the device.
fn check_built_in_pack() {
    let [chemistry, cells] = ["PACK_CHEMISTRY", "PACK_CELLS"].map(|name| {
        println!("cargo:rerun-if-env-changed={name}");
        env::var(name).ok()
    });
    if let Err(error) = Pack::built_in(chemistry.as_deref(), cells.as_deref()) {
        panic!("{error}");
    }
}

/// The page ships gzipped (served with `Content-Encoding: gzip`): a third of
/// its size in flash. Zopfli squeezes harder than `gzip -9`, and every
/// browser unpacks it the same way. It takes seconds, so an unchanged page
/// keeps the last result (this script reruns on every code change).
fn gzip_page() -> Result<(), Failure> {
    let page = Path::new("ui/index.html");
    println!("cargo:rerun-if-changed={}", page.display());
    let source = fs::read(page)?;
    let out_dir = env::var("OUT_DIR")?;
    let (out, mark) = (
        Path::new(&out_dir).join("index.html.gz"),
        Path::new(&out_dir).join("index.html.hash"),
    );
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    let hash = hasher.finish().to_string();
    if out.exists() && fs::read_to_string(&mark).ok().as_deref() == Some(hash.as_str()) {
        return Ok(());
    }
    let options = zopfli::Options {
        iteration_count: NonZeroU64::MIN.saturating_add(99),
        ..Default::default()
    };
    let mut packed = Vec::new();
    zopfli::compress(options, zopfli::Format::Gzip, &source[..], &mut packed)?;
    fs::write(out, packed)?;
    fs::write(mark, hash)?;
    Ok(())
}

/// The version in the image header (`esp_app_desc!` in main.rs reads
/// CARGO_PKG_VERSION): the commit, with `-dirty` for uncommitted changes.
/// Reruns on a new commit and on any change to the code, so the stamp never
/// lags behind what was built.
fn stamp_version() {
    for path in [
        "../.git/HEAD",
        "../.git/index",
        "src",
        "ui",
        "Cargo.toml",
        "sdkconfig.defaults",
        "../power-core/src",
        "../power-core/Cargo.toml",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let described = Command::new("git")
        .args(["describe", "--always", "--dirty"])
        .output();
    let version = match described {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        _ => "unknown".to_string(),
    };
    println!("cargo:rustc-env=CARGO_PKG_VERSION={version}");
}
