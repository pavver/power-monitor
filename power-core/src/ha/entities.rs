//! Every entity the device can announce, and what it needs fitted.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Needs {
    Always,
    Mains2,
    Divider,
    Charge,
    /// An inverter with at least this many grid phases.
    Phase(u8),
}

pub(super) struct Entity {
    pub key: &'static str,
    pub binary: bool,
    pub name: &'static str,
    pub unit: Option<&'static str>,
    pub class: Option<&'static str>,
    pub needs: Needs,
    /// A counter that only grows (or starts again from zero).
    pub counter: bool,
}

const fn sensor(
    key: &'static str,
    name: &'static str,
    unit: &'static str,
    class: &'static str,
    needs: Needs,
) -> Entity {
    Entity {
        key,
        binary: false,
        name,
        unit: Some(unit),
        class: Some(class),
        needs,
        counter: false,
    }
}

const fn power(key: &'static str, name: &'static str) -> Entity {
    sensor(key, name, "W", "power", Needs::Phase(1))
}

const fn grid_voltage(key: &'static str, name: &'static str, phase: u8) -> Entity {
    sensor(key, name, "V", "voltage", Needs::Phase(phase))
}

const fn energy(key: &'static str, name: &'static str) -> Entity {
    Entity {
        counter: true,
        ..sensor(key, name, "kWh", "energy", Needs::Phase(1))
    }
}

pub(super) const ENTITIES: [Entity; 19] = [
    Entity {
        key: "mains1",
        binary: true,
        name: "Мережа 1",
        unit: None,
        class: Some("power"),
        needs: Needs::Always,
        counter: false,
    },
    Entity {
        key: "mains2",
        binary: true,
        name: "Мережа 2",
        unit: None,
        class: Some("power"),
        needs: Needs::Mains2,
        counter: false,
    },
    sensor(
        "battery_voltage",
        "Напруга акумулятора",
        "V",
        "voltage",
        Needs::Divider,
    ),
    sensor(
        "battery_soc",
        "Заряд акумулятора",
        "%",
        "battery",
        Needs::Charge,
    ),
    power("inverter_solar_power", "Сонце"),
    power("inverter_grid_power", "Мережа (+ купівля, − продаж)"),
    power("inverter_load_power", "Будинок"),
    power("inverter_battery_power", "Акумулятор (+ розряд, − заряд)"),
    sensor(
        "inverter_battery_voltage",
        "Напруга акумулятора (інвертор)",
        "V",
        "voltage",
        Needs::Phase(1),
    ),
    sensor(
        "inverter_temperature",
        "Температура інвертора",
        "°C",
        "temperature",
        Needs::Phase(1),
    ),
    grid_voltage("inverter_grid_voltage_1", "Напруга мережі L1", 1),
    grid_voltage("inverter_grid_voltage_2", "Напруга мережі L2", 2),
    grid_voltage("inverter_grid_voltage_3", "Напруга мережі L3", 3),
    energy("inverter_solar_energy", "Енергія сонця"),
    energy("inverter_bought_energy", "Куплено з мережі"),
    energy("inverter_sold_energy", "Продано в мережу"),
    energy("inverter_charged_energy", "Заряджено в акумулятор"),
    energy("inverter_discharged_energy", "Віддано акумулятором"),
    energy("inverter_load_energy", "Спожито будинком"),
];
