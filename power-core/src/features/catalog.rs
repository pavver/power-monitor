//! The catalog: every feature an admin can pick, with what it needs and
//! what it costs.

use super::{Base, Cost, Feature, Group};

/// Every feature, in the order a build lists them.
pub const CATALOG: [Feature; 17] = [
    Feature {
        id: "telegram",
        title: "Telegram-бот",
        group: None,
        needs: &[Base::Tls, Base::Texts],
        variables: &["BOT_TOKEN", "BOT_CHAT_ID", "BOT_THREAD_ID"],
        // With a bot sending to a chat.
        cost: Some(Cost {
            flash_kb: 130,
            heap_kb: 18,
        }),
    },
    Feature {
        id: "mqtt",
        title: "MQTT (Home Assistant)",
        group: None,
        needs: &[],
        variables: &[
            "MQTT_ENABLED",
            "MQTT_HOST",
            "MQTT_PORT",
            "MQTT_USER",
            "MQTT_PASSWORD",
        ],
        // Connected to a broker on the home network.
        cost: Some(Cost {
            flash_kb: 83,
            heap_kb: 18,
        }),
    },
    Feature {
        id: "remote",
        title: "Віддалена підтримка",
        group: None,
        needs: &[Base::Tls],
        variables: &["REMOTE_SERVER", "DEVICE_ID", "DEVICE_SECRET"],
        cost: Some(Cost {
            flash_kb: 49,
            heap_kb: 6,
        }),
    },
    Feature {
        id: "bms-jk",
        title: "JK BMS (Bluetooth)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &["BMS_ADDRESS", "BMS_NAME"],
        // In the Bluetooth base's.
        cost: Some(Cost {
            flash_kb: 0,
            heap_kb: 0,
        }),
    },
    // The newer ANT modules (ANT-BLE…ZMUB): Bluetooth with its own
    // protocol (power_core::ant).
    Feature {
        id: "bms-ant",
        title: "ANT BMS (Bluetooth)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &["BMS_ADDRESS", "BMS_NAME"],
        // Measured reading a 16S module: 3 KB over the Bluetooth base's
        // flash, and 49 KB of heap, within its 94.
        cost: Some(Cost {
            flash_kb: 3,
            heap_kb: 0,
        }),
    },
    // A Felicity battery over Wi-Fi (power_core::felicity): found on the
    // home network, or on the air by its own access point and given the
    // home network by a short visit there. No Bluetooth.
    Feature {
        id: "bms-felicity",
        title: "Felicity по Wi-Fi",
        group: Some(Group::Bms),
        needs: &[],
        variables: &[],
        // Reading a battery every 10 s, searching the home network for it
        // when it stopped answering, the network thread's bigger stack.
        cost: Some(Cost {
            flash_kb: 95,
            heap_kb: 16,
        }),
    },
    // An ANT BMS (2021 and later) wired to the BMS line's TTL socket at
    // 19200 baud: the frames are Bluetooth's (power_core::ant).
    Feature {
        id: "bms-ant-ttl",
        title: "ANT BMS (дріт, TTL)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no BMS on the line: the UART driver, the
        // thread's stack and ANT's frames.
        cost: Some(Cost {
            flash_kb: 48,
            heap_kb: 10,
        }),
    },
    // A JK-PB wired to the BMS line's RS485 at 115200 baud, on the
    // pack's parallel bus (power_core::jk_pb).
    Feature {
        id: "bms-jk-rs485",
        title: "JK-PB BMS (дріт, RS485)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no pack on the line (each time along
        // addresses 1–15): the UART driver, the thread's stack, JK02's frames.
        cost: Some(Cost {
            flash_kb: 51,
            heap_kb: 10,
        }),
    },
    // A Felicity battery wired to the BMS line's RS485 at 9600 baud
    // (power_core::felicity_rs485).
    Feature {
        id: "bms-felicity-rs485",
        title: "Felicity (дріт, RS485)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 2 s with no pack on the line (each time along
        // addresses 1–15).
        cost: Some(Cost {
            flash_kb: 48,
            heap_kb: 10,
        }),
    },
    // Whichever wired BMS answers on the BMS line (JK-PB, Felicity,
    // ANT): found by trying each, kept in NVS, then read.
    Feature {
        id: "bms-wired-auto",
        title: "BMS дротом (визначити й читати)",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        // Searching every round with no BMS on the line: the three
        // protocols and the search.
        cost: Some(Cost {
            flash_kb: 57,
            heap_kb: 10,
        }),
    },
    // For a board whose BMS is not known yet: it says which one is near
    // (power_core::bms) and which feature reads it, and reads nothing.
    Feature {
        id: "bms-probe",
        title: "Пошук BMS (визначити тип)",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &[],
        // Beyond the Bluetooth base's, measured with JK's: the search for
        // Felicity batteries, and the heap of a search that asked an ANT.
        cost: Some(Cost {
            flash_kb: 12,
            heap_kb: 1,
        }),
    },
    // A 3-phase Deye hybrid inverter on RS485 (power_core::deye::three).
    Feature {
        id: "inverter-deye-3p",
        title: "Інвертор Deye (3 фази, RS485)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line; the UART driver
        // and the thread's stack.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // A single-phase Deye hybrid inverter on RS485 (power_core::deye::one).
    Feature {
        id: "inverter-deye-1p",
        title: "Інвертор Deye (1 фаза, RS485)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // As Deye's 3-phase, with the days and the meter kept in NVS
        // since (measured after them; the others before).
        cost: Some(Cost {
            flash_kb: 33,
            heap_kb: 10,
        }),
    },
    // Anenji's 6.2 kW (power_core::anenji::six), RS232.
    Feature {
        id: "inverter-anenji-6k",
        title: "Інвертор Anenji 6,2 кВт (RS232)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line, as Deye's.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // Anenji's 11 kW (power_core::anenji::eleven), RS232.
    Feature {
        id: "inverter-anenji-11k",
        title: "Інвертор Anenji 11 кВт (RS232)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with no inverter on the line, as Deye's.
        cost: Some(Cost {
            flash_kb: 26,
            heap_kb: 10,
        }),
    },
    // Which inverter answers on the line (power_core::inverter_probe) and
    // which feature reads it; reads nothing.
    Feature {
        id: "inverter-probe",
        title: "Пошук інвертора (визначити тип)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Asking every 10 s with nothing on the line: the UART driver and
        // the thread's stack, as the reading ones.
        cost: Some(Cost {
            flash_kb: 23,
            heap_kb: 10,
        }),
    },
    // Whichever inverter answers on the inverter line: found as
    // inverter-probe finds it, kept in NVS, then read with its map.
    Feature {
        id: "inverter-auto",
        title: "Інвертор (визначити й читати)",
        group: Some(Group::Inverter),
        needs: &[Base::Uart],
        variables: &[],
        // Searching every 10 s with no inverter on the line, the four maps;
        // the line opens only for a question then.
        cost: Some(Cost {
            flash_kb: 39,
            heap_kb: 6,
        }),
    },
];
