//! The settings a build may carry for whoever installs the board (the
//! preset), folded away in the build form: most devices leave them to the
//! owner.

use leptos::prelude::*;
use operator_ui::prelude::*;

/// The preset's text fields: the form field (the build variable in lower
/// case), its label, a hint, whether it is a secret, and the heading of the
/// group it starts. MQTT_ENABLED is the switch.
pub const PRESET: [(&str, &str, &str, bool, Option<&str>); 13] = [
    (
        "wifi_ssid",
        "Назва мережі",
        "Назва мережі",
        false,
        Some("Wi-Fi"),
    ),
    (
        "wifi_password",
        "Пароль Wi-Fi",
        "Пароль, порожньо — відкрита мережа",
        true,
        None,
    ),
    (
        "bot_token",
        "Токен бота",
        "Токен бота, 123456789:AAH…",
        true,
        Some("Telegram"),
    ),
    (
        "bot_chat_id",
        "Chat ID",
        "Chat ID, -1001234567890",
        false,
        None,
    ),
    (
        "bot_thread_id",
        "Гілка форуму",
        "Гілка форуму, необов'язково",
        false,
        None,
    ),
    (
        "page_password",
        "Пароль панелі",
        "Пароль панелі, 4–64 символи",
        true,
        Some("Панель"),
    ),
    (
        "time_zone",
        "Часовий пояс (POSIX TZ)",
        "Часовий пояс POSIX TZ, порожньо — Київ",
        false,
        None,
    ),
    (
        "mqtt_host",
        "Брокер",
        "Брокер, homeassistant.local",
        false,
        Some("Home Assistant (MQTT), порожні поля — типові"),
    ),
    ("mqtt_port", "Порт", "Порт, 1883", false, None),
    ("mqtt_user", "Логін", "Логін, mqttuser", false, None),
    (
        "mqtt_password",
        "Пароль MQTT",
        "Пароль MQTT, типовий",
        true,
        None,
    ),
    (
        "bms_address",
        "Адреса BMS",
        "Адреса JK BMS, AA:BB:CC:DD:EE:FF",
        false,
        Some("BMS"),
    ),
    (
        "bms_name",
        "Назва BMS",
        "Назва BMS, як вона себе називає",
        false,
        None,
    ),
];

/// The settings to build in, folded away: most devices leave them to the owner.
#[component]
pub fn PresetFields(
    preset: [RwSignal<String>; 13],
    mqtt_enabled: RwSignal<bool>,
    initially_open: bool,
) -> impl IntoView {
    let fields = PRESET
        .iter()
        .zip(preset)
        .map(|(&(name, label, hint, secret, group), value)| {
            let heading = group.map(|group| view! { <label class="admin-label">{group}</label> });
            // The switch goes first in its group.
            let mqtt = (name == "mqtt_host").then(|| view! {
                <ListItem
                    title=Signal::stored("MQTT увімкнено".to_string())
                    trailing=ViewFn::from(move || view! {
                        <AsyncSwitch
                            checked=mqtt_enabled
                            on_toggle=AsyncAction::new(move |on: bool| {
                                mqtt_enabled.set(on);
                                async move { ActionResult::Success }
                            })
                            label="MQTT увімкнено"
                        />
                    })
                />
            });
            view! {
                {heading}
                {mqtt}
                <TextField value placeholder=Signal::stored(hint.to_string()) label=label.to_string() password=secret/>
            }
        })
        .collect_view();
    view! {
        <Collapsible
            initially_open
            title=Signal::stored("Налаштування для монтажника".to_string())
            subtitle=Signal::stored("необов'язково: вшиваються в прошивку, власник може змінити".to_string())
        >
            {fields}
        </Collapsible>
    }
}
