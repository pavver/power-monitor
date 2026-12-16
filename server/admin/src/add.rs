//! Adding a device: the admin gives what the board has and, optionally, the
//! settings to build in for the installer (the preset); the server makes
//! its id and secret, and the new device's card shows its build. The same
//! form changes an added device's build: the next image carries it.

use leptos::prelude::*;
use leptos::task::spawn_local;
use operator_ui::prelude::*;

use crate::api::{self, Reply};
use crate::features::FeatureFields;
use crate::model::Build;
use crate::state::Admin;

/// The preset's text fields: the form field (the build variable in lower
/// case), its label, a hint, whether it is a secret, and the heading of the
/// group it starts. MQTT_ENABLED is the switch.
const PRESET: [(&str, &str, &str, bool, Option<&str>); 13] = [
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

/// What the add form holds until it is sent: made by the screen, shared
/// by the button on the side and the form where the panel goes.
#[derive(Clone, Copy)]
pub struct Draft {
    label: RwSignal<String>,
    note: RwSignal<String>,
    top: RwSignal<String>,
    bottom: RwSignal<String>,
    mains2: RwSignal<bool>,
    /// Chemistry and cells of the pack without a BMS.
    pack: [RwSignal<String>; 2],
    /// Mains 1, mains 2, battery.
    pins: [RwSignal<String>; 3],
    preset: [RwSignal<String>; 13],
    mqtt_enabled: RwSignal<bool>,
    /// `None`: all of them, as a device from before features has.
    features: RwSignal<Option<Vec<String>>>,
    error: RwSignal<Option<String>>,
}

impl Draft {
    pub fn new() -> Self {
        Self {
            label: RwSignal::new(String::new()),
            note: RwSignal::new(String::new()),
            top: RwSignal::new(String::new()),
            bottom: RwSignal::new(String::new()),
            mains2: RwSignal::new(false),
            pack: std::array::from_fn(|_| RwSignal::new(String::new())),
            pins: std::array::from_fn(|_| RwSignal::new(String::new())),
            preset: std::array::from_fn(|_| RwSignal::new(String::new())),
            mqtt_enabled: RwSignal::new(false),
            features: RwSignal::new(None),
            error: RwSignal::new(None),
        }
    }

    /// The form filled with what `env` (a device's build variables) says.
    fn fill(self, env: &[(String, String)]) {
        self.clear();
        let given = |name: &str| {
            env.iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        self.top.set(given("DIVIDER_TOP_OHM").unwrap_or_default());
        self.bottom
            .set(given("DIVIDER_BOTTOM_OHM").unwrap_or_default());
        self.mains2.set(given("MAINS2").as_deref() == Some("1"));
        self.features.set(given("FEATURES").map(|list| {
            list.split(',')
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect()
        }));
        for (name, field) in [
            "PACK_CHEMISTRY",
            "PACK_CELLS",
            "PIN_MAINS1",
            "PIN_MAINS2",
            "PIN_BATTERY",
        ]
        .into_iter()
        .zip(self.pack.into_iter().chain(self.pins))
        {
            field.set(given(name).unwrap_or_default());
        }
        self.mqtt_enabled
            .set(given("MQTT_ENABLED").as_deref() == Some("1"));
        for ((name, ..), field) in PRESET.iter().zip(self.preset) {
            field.set(given(name).unwrap_or_default());
        }
    }

    fn clear(self) {
        for field in [self.label, self.note, self.top, self.bottom]
            .into_iter()
            .chain(self.pack)
            .chain(self.pins)
            .chain(self.preset)
        {
            field.set(String::new());
        }
        self.mains2.set(false);
        self.mqtt_enabled.set(false);
        self.features.set(None);
        self.error.set(None);
    }

    /// Adds a device, or with `rebuilding` changes that device's build.
    async fn send(self, admin: Admin) -> ActionResult {
        let rebuilding = admin.rebuilding.get_untracked();
        let (label, note) = (self.label.get_untracked(), self.note.get_untracked());
        let (top, bottom) = (self.top.get_untracked(), self.bottom.get_untracked());
        let mains2 = if self.mains2.get_untracked() { "1" } else { "" };
        let preset: Vec<String> = self
            .preset
            .iter()
            .map(|field| field.get_untracked())
            .collect();
        let mqtt_enabled = if self.mqtt_enabled.get_untracked() {
            "1"
        } else {
            ""
        };
        let [pin_mains1, pin_mains2, pin_battery] = self.pins.map(|field| field.get_untracked());
        let [chemistry, cells] = self.pack.map(|field| field.get_untracked());
        let features = self.features.get_untracked().map(|list| list.join(","));
        let mut params = vec![
            ("divider_top_ohm", top.as_str()),
            ("divider_bottom_ohm", bottom.as_str()),
            ("mains2", mains2),
            ("pack_chemistry", chemistry.as_str()),
            ("pack_cells", cells.as_str()),
            ("pin_mains1", pin_mains1.as_str()),
            ("pin_mains2", pin_mains2.as_str()),
            ("pin_battery", pin_battery.as_str()),
            ("mqtt_enabled", mqtt_enabled),
        ];
        if rebuilding.is_none() {
            params.extend([("label", label.as_str()), ("note", note.as_str())]);
        }
        if let Some(features) = &features {
            params.push(("features", features.as_str()));
        }
        params.extend(
            PRESET
                .iter()
                .zip(&preset)
                .map(|((name, ..), value)| (*name, value.as_str())),
        );
        let url = rebuilding
            .as_ref()
            .map_or("/admin/devices".to_string(), |id| {
                format!("/admin/devices/{id}/build")
            });
        match api::post(&url, &params).await {
            Reply::Ok(body) => {
                self.clear();
                admin.building.set(false);
                admin.rebuilding.set(None);
                if let Some(id) = body.get("id").and_then(|id| id.as_str()) {
                    admin.opening.set(None);
                    admin.selected_id.set(Some(id.to_string()));
                }
                spawn_local(admin.refresh());
                ActionResult::Success
            }
            Reply::Login => {
                admin.show_login();
                ActionResult::Error(Some("Потрібно увійти знову".to_string()))
            }
            Reply::Failed(error) => {
                let error = error.unwrap_or_else(|| "Помилка".to_string());
                self.error.set(Some(error.clone()));
                ActionResult::Error(Some(error))
            }
        }
    }
}

/// The "add a device" button on the side: its form opens where the panel goes.
#[component]
pub fn AddButton(admin: Admin, draft: Draft) -> impl IntoView {
    view! {
        <div class="admin-actions admin-add-button">
            <ActionButton
                text=Signal::stored("Додати пристрій".to_string())
                on_click=AsyncAction::new(move |()| {
                    draft.clear();
                    admin.rebuilding.set(None);
                    admin.building.set(true);
                    admin.collapse_if_narrow();
                    async move { ActionResult::Success }
                })
            />
        </div>
    }
}

/// The form adding a device, or changing an added one's build, in place of
/// the panel (which stays loaded behind it).
#[component]
pub fn BuildForm(admin: Admin, draft: Draft) -> impl IntoView {
    // "Змінити збірку" on a card: the form, filled with that device's build.
    Effect::new(move |_| {
        let Some(id) = admin.rebuilding.get() else {
            return;
        };
        let env = admin.devices.with_untracked(|devices| {
            devices
                .iter()
                .find(|d| d.id == id)
                .and_then(|d| d.build.clone())
                .map(|b| b.env)
        });
        draft.fill(&env.unwrap_or_default());
        admin.building.set(true);
        admin.collapse_if_narrow();
    });
    view! {
        {move || if !admin.building.get() {
            ().into_any()
        } else {
            let rebuilding = admin.rebuilding.get();
            let title = rebuilding.as_ref().map_or("Новий пристрій".to_string(), |id| format!("Збірка пристрою {id}"));
            let send = if rebuilding.is_some() { "Зберегти" } else { "Додати" };
            let naming = rebuilding.is_none().then(|| view! {
                <label class="admin-label">"Назва в адмінці"</label>
                <TextField value=draft.label placeholder=Signal::stored("Дача".to_string()) label="Назва в адмінці"/>
                <label class="admin-label">"Опис"</label>
                <TextField value=draft.note placeholder=Signal::stored("Щиток у гаражі, клієнт Іван".to_string()) label="Опис"/>
            });
            let hint = rebuilding.is_some().then(|| view! {
                <p class="admin-muted admin-small">"Діє з наступної прошивки: зберіть її заново і оновіть пристрій. Вшите діє, поки власник не збереже своє на панелі."</p>
            });
            view! {
                <div class="admin-form-area">
                <div class="admin-card admin-add">
                    <span class="admin-devhead-title">{title}</span>
                    {hint}
                    {naming}
                    <FeatureFields chosen=draft.features/>
                    <label class="admin-label">"Дільник напруги, Ом (порожньо — як на схемі)"</label>
                    <TextField value=draft.top placeholder=Signal::stored("Верхній, 268600".to_string()) label="Верхній резистор"/>
                    <TextField value=draft.bottom placeholder=Signal::stored("Нижній, 10000".to_string()) label="Нижній резистор"/>
                    <PackFields draft/>
                    <ListItem
                        title=Signal::stored("Мережа 2".to_string())
                        subtitle=Signal::stored("другий вхід під'єднано".to_string())
                        trailing=ViewFn::from(move || view! {
                            <AsyncSwitch
                                checked=draft.mains2
                                on_toggle=AsyncAction::new(move |on: bool| {
                                    draft.mains2.set(on);
                                    async move { ActionResult::Success }
                                })
                                label="Мережа 2"
                            />
                        })
                    />
                    <PinFields draft/>
                    <PresetFields draft initially_open=rebuilding.is_some()/>
                    <div class="admin-actions">
                        <ActionButton
                            text=Signal::stored(send.to_string())
                            on_click=AsyncAction::new(move |()| draft.send(admin))
                        />
                        <ActionButton
                            text=Signal::stored("Скасувати".to_string())
                            on_click=AsyncAction::new(move |()| {
                                draft.clear();
                                admin.building.set(false);
                                admin.rebuilding.set(None);
                                async move { ActionResult::Success }
                            })
                        />
                    </div>
                    {move || draft.error.get().map(|error| view! {
                        <Banner tone=Tone::Error text=Signal::stored(error)/>
                    })}
                </div>
                </div>
            }.into_any()
        }}
    }
}

/// The boards the project has: mains 1, mains 2, battery. The KiCad board
/// keeps the breadboard's pins.
const BOARDS: [(&str, [&str; 3]); 1] = [("Макетка і плата KiCad", ["4", "27", "34"])];

/// The ESP32 pins the board wires, typed or taken from a known board.
#[component]
fn PinFields(draft: Draft) -> impl IntoView {
    let boards = BOARDS
        .iter()
        .map(|&(name, pins)| {
            view! {
                <ActionButton
                    text=Signal::stored(name.to_string())
                    on_click=AsyncAction::new(move |()| {
                        for (field, pin) in draft.pins.iter().zip(pins) {
                            field.set(pin.to_string());
                        }
                        async move { ActionResult::Success }
                    })
                />
            }
        })
        .collect_view();
    let [mains1, mains2, battery] = draft.pins;
    view! {
        <label class="admin-label">"Піни ESP32 (порожньо — як на макетці й платі KiCad)"</label>
        <div class="admin-actions">{boards}</div>
        <label class="admin-label">"Мережа 1, GPIO"</label>
        <TextField value=mains1 placeholder=Signal::stored("4".to_string()) label="Пін мережі 1"/>
        <label class="admin-label">"Мережа 2, GPIO"</label>
        <TextField value=mains2 placeholder=Signal::stored("27".to_string()) label="Пін мережі 2"/>
        <label class="admin-label">"Акумулятор (ADC1), GPIO"</label>
        <TextField value=battery placeholder=Signal::stored("34".to_string()) label="Пін акумулятора"/>
        <p class="admin-muted admin-small">"Кожен вхід мережі підтягується до 3.3 В резистором на платі (100 кОм), вбудована підтяжка не вмикається."</p>
    }
}

/// The pack the charge is estimated for without a BMS, until the owner
/// chooses on the device's page.
#[component]
fn PackFields(draft: Draft) -> impl IntoView {
    let [chemistry, cells] = draft.pack;
    view! {
        <label class="admin-label">"Акумулятор без BMS (порожньо — заряд не рахується)"</label>
        <div class="admin-actions">
            <ActionButton
                text=Signal::stored("LiFePO4 16S".to_string())
                on_click=AsyncAction::new(move |()| {
                    chemistry.set("lifepo4".to_string());
                    cells.set("16".to_string());
                    async move { ActionResult::Success }
                })
            />
        </div>
        <label class="admin-label">"Тип: lifepo4, liion або lead"</label>
        <TextField value=chemistry placeholder=Signal::stored("lifepo4".to_string()) label="Тип акумулятора"/>
        <label class="admin-label">"Комірок послідовно"</label>
        <TextField value=cells placeholder=Signal::stored("16".to_string()) label="Кількість комірок"/>
    }
}

/// The settings to build in, folded away: most devices leave them to the owner.
#[component]
fn PresetFields(draft: Draft, initially_open: bool) -> impl IntoView {
    let fields = PRESET
        .iter()
        .zip(draft.preset)
        .map(|(&(name, label, hint, secret, group), value)| {
            let heading = group.map(|group| view! { <label class="admin-label">{group}</label> });
            // The switch goes first in its group.
            let mqtt = (name == "mqtt_host").then(|| view! {
                <ListItem
                    title=Signal::stored("MQTT увімкнено".to_string())
                    trailing=ViewFn::from(move || view! {
                        <AsyncSwitch
                            checked=draft.mqtt_enabled
                            on_toggle=AsyncAction::new(move |on: bool| {
                                draft.mqtt_enabled.set(on);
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

/// The button that opens the form changing an added device's build.
#[component]
pub fn BuildButton(admin: Admin, id: String) -> impl IntoView {
    view! {
        <ActionButton
            text=Signal::stored("Змінити збірку".to_string())
            on_click=AsyncAction::new(move |()| {
                admin.rebuilding.set(Some(id.clone()));
                async move { ActionResult::Success }
            })
        />
    }
}

/// What a device's firmware is built with, and the line that builds it.
#[component]
pub fn BuildInfo(admin: Admin, of: Build) -> impl IntoView {
    if admin.build_token.get_untracked().is_none() {
        spawn_local(async move {
            if let Reply::Ok(body) = api::get("/admin/api/build-token").await {
                admin.build_token.set(
                    body.get("token")
                        .and_then(|t| t.as_str())
                        .map(str::to_string),
                );
            }
        });
    }
    let token = Signal::derive(move || admin.build_token.get().unwrap_or_default());
    let rows = of
        .env
        .into_iter()
        .map(|(name, value)| view! { <Property label=name value=Signal::stored(value) copyable=true/> })
        .collect_view();
    view! {
        <div class="admin-build">
            <span class="admin-label">"Збірка прошивки"</span>
            // Not a CodeBlock: its scrollbar reads a disposed node when the card goes.
            <PropertyList>
                {rows}
                <Property label="Команда" value=Signal::stored(of.command) copyable=true/>
                <Property label="Токен для flash.sh --device" value=token copyable=true/>
            </PropertyList>
        </div>
    }
}
