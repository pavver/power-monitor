//! Adding a device: the admin gives what the board has; the server makes
//! its id and secret, and the new device's card shows its build.

use leptos::prelude::*;
use leptos::task::spawn_local;
use operator_ui::prelude::*;

use crate::api::{self, Reply};
use crate::model::Build;
use crate::state::Admin;

/// What the add form holds until it is sent.
#[derive(Clone, Copy)]
struct Draft {
    label: RwSignal<String>,
    note: RwSignal<String>,
    top: RwSignal<String>,
    bottom: RwSignal<String>,
    mains2: RwSignal<bool>,
    error: RwSignal<Option<String>>,
}

impl Draft {
    fn new() -> Self {
        Self {
            label: RwSignal::new(String::new()),
            note: RwSignal::new(String::new()),
            top: RwSignal::new(String::new()),
            bottom: RwSignal::new(String::new()),
            mains2: RwSignal::new(false),
            error: RwSignal::new(None),
        }
    }

    fn clear(self) {
        for field in [self.label, self.note, self.top, self.bottom] {
            field.set(String::new());
        }
        self.mains2.set(false);
        self.error.set(None);
    }

    async fn send(self, admin: Admin, open: RwSignal<bool>) -> ActionResult {
        let (label, note) = (self.label.get_untracked(), self.note.get_untracked());
        let (top, bottom) = (self.top.get_untracked(), self.bottom.get_untracked());
        let mains2 = if self.mains2.get_untracked() { "1" } else { "" };
        let params = [("label", label.as_str()), ("note", note.as_str()), ("divider_top_ohm", top.as_str()), ("divider_bottom_ohm", bottom.as_str()), ("mains2", mains2)];
        match api::post("/admin/devices", &params).await {
            Reply::Ok(body) => {
                self.clear();
                open.set(false);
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

/// The "add a device" button, and its form once pressed.
#[component]
pub fn AddDevice(admin: Admin) -> impl IntoView {
    let open = RwSignal::new(false);
    let draft = Draft::new();
    view! {
        {move || if !open.get() {
            view! {
                <div class="admin-actions admin-add">
                    <ActionButton
                        text=Signal::stored("Додати пристрій".to_string())
                        on_click=AsyncAction::new(move |()| {
                            open.set(true);
                            async move { ActionResult::Success }
                        })
                    />
                </div>
            }.into_any()
        } else {
            view! {
                <div class="admin-card admin-add">
                    <span class="admin-devhead-title">"Новий пристрій"</span>
                    <label class="admin-label">"Назва в адмінці"</label>
                    <TextField value=draft.label placeholder=Signal::stored("Дача".to_string()) label="Назва в адмінці"/>
                    <label class="admin-label">"Опис"</label>
                    <TextField value=draft.note placeholder=Signal::stored("Щиток у гаражі, клієнт Іван".to_string()) label="Опис"/>
                    <label class="admin-label">"Дільник напруги, Ом (порожньо — як на схемі)"</label>
                    <TextField value=draft.top placeholder=Signal::stored("Верхній, 268600".to_string()) label="Верхній резистор"/>
                    <TextField value=draft.bottom placeholder=Signal::stored("Нижній, 10000".to_string()) label="Нижній резистор"/>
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
                    <div class="admin-actions">
                        <ActionButton
                            text=Signal::stored("Додати".to_string())
                            on_click=AsyncAction::new(move |()| draft.send(admin, open))
                        />
                        <ActionButton
                            text=Signal::stored("Скасувати".to_string())
                            on_click=AsyncAction::new(move |()| {
                                draft.clear();
                                open.set(false);
                                async move { ActionResult::Success }
                            })
                        />
                    </div>
                    {move || draft.error.get().map(|error| view! {
                        <Banner tone=Tone::Error text=Signal::stored(error)/>
                    })}
                </div>
            }.into_any()
        }}
    }
}

/// What a device's firmware is built with, and the line that builds it.
#[component]
pub fn BuildInfo(admin: Admin, of: Build) -> impl IntoView {
    if admin.build_token.get_untracked().is_none() {
        spawn_local(async move {
            if let Reply::Ok(body) = api::get("/admin/api/build-token").await {
                admin.build_token.set(body.get("token").and_then(|t| t.as_str()).map(str::to_string));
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
