//! The device screen: the list on the side and the picked device's panel.

use leptos::prelude::*;
use operator_ui::prelude::*;
use wasm_bindgen::JsCast;

use crate::add::{AddButton, BuildButton, BuildForm, BuildInfo, Draft};
use crate::journal::{JournalButton, JournalView};
use crate::label::{LabelButton, LabelForm, Note};
use crate::model::DeviceItem;
use crate::panel;
use crate::state::Admin;

#[component]
pub fn DevicesScreen(admin: Admin) -> impl IntoView {
    let draft = Draft::new();
    view! {
        <div class="admin-workspace" data-narrow=move || admin.is_narrow.get().then_some("")>
            <SidePanel title=Signal::stored("Пристрої".to_string()) collapsed=admin.side_collapsed width=85.0>
                <AddButton admin draft/>
                <LabelForm admin/>
                <JournalView admin/>
                {move || {
                    let list = admin.devices.get();
                    let messages = admin.device_messages.get();
                    if list.is_empty() {
                        view! {
                            <div class="admin-devices-empty">
                                <EmptyState
                                    title="Пристроїв ще немає".to_string()
                                    description="Додайте пристрій, зберіть для нього прошивку, і він з'явиться тут на першій перевірці.".to_string()
                                    compact=true
                                />
                            </div>
                        }
                            .into_any()
                    } else {
                        let cards = list
                            .into_iter()
                            .map(|device| {
                                let message = messages.get(&device.id).cloned();
                                view! { <DeviceCard admin device message/> }
                            })
                            .collect_view();
                        view! { <div class="admin-device-list">{cards}</div> }.into_any()
                    }
                }}
            </SidePanel>
            <div class="admin-panel-container">
                <BuildForm admin draft/>
                <div class="admin-panel-slot" class:admin-hidden=move || admin.building.get()>
                    <PanelArea admin/>
                </div>
            </div>
        </div>
    }
}

#[component]
fn DeviceCard(admin: Admin, device: DeviceItem, message: Option<(Tone, String)>) -> impl IntoView {
    let id = device.id.clone();
    let selected = {
        let id = id.clone();
        Signal::derive(move || admin.selected_id.get().as_deref() == Some(id.as_str()))
    };
    let (badge_status, badge_text) = device.badge();
    let (card_id, head_id, wait_id, end_id, cancel_id) =
        (id.clone(), id.clone(), id.clone(), id.clone(), id);
    let forget_target = device.clone();
    view! {
        <div
            class="admin-dev-card"
            data-selected=move || selected.get().then_some("")
            on:click=move |ev| {
                // The card's own controls do their own thing. The path is the
                // one taken by the click: a control that redraws itself on it
                // (a button showing it is busy) has left the page by now.
                let on_control = ev
                    .composed_path()
                    .iter()
                    .filter_map(|node| node.dyn_into::<web_sys::Element>().ok())
                    .any(|node| node.matches("button, input, [role=switch], [role=button]").unwrap_or(false));
                if !on_control {
                    admin.select(card_id.clone());
                }
            }
        >
            <div class="admin-devhead" on:click=move |_| admin.select(head_id.clone())>
                <div class="admin-devhead-row">
                    <span class="admin-devhead-title">{device.display_name().to_string()}</span>
                    <div class="admin-devhead-badges">
                        <StatusBadge status=Signal::stored(badge_status) text=Signal::stored(badge_text.to_string())/>
                        {device.requested.then(|| view! {
                            <StatusBadge
                                status=Signal::stored(PresenceStatus::Pending)
                                text=Signal::stored("запитано".to_string())
                            />
                        })}
                    </div>
                </div>
                <span class="admin-devhead-meta">{device.display_meta()}</span>
            </div>
            <Note note=device.note.clone()/>
            {device.setup.clone().map(|setup| view! {
                <ListItem
                    title=Signal::stored(format!("Точка доступу {}", setup.ssid))
                    subtitle=Signal::stored(format!(
                        "пароль {}, і панелі, поки власник не змінив",
                        setup.password
                    ))
                />
            })}

            <ListItem
                title=Signal::stored("Чекаю пристрій".to_string())
                subtitle=Signal::stored("перевірка кожні 2 хв замість щогодини".to_string())
                trailing=ViewFn::from(move || {
                    let id = wait_id.clone();
                    view! {
                        <AsyncSwitch
                            checked=Signal::stored(device.waiting)
                            on_toggle=AsyncAction::new(move |on: bool| admin.set_waiting(id.clone(), on))
                            label="Чекаю пристрій"
                        />
                    }
                })
            />

            <div class="admin-actions">
                {device.online.then(|| view! {
                    <ActionButton
                        text=Signal::stored("Завершити сесію".to_string())
                        on_click=AsyncAction::new(move |()| admin.end_session(end_id.clone()))
                    />
                }).or_else(|| device.requested.then(|| view! {
                    <ActionButton
                        text=Signal::stored("Скасувати запит".to_string())
                        on_click=AsyncAction::new(move |()| admin.cancel_request(cancel_id.clone()))
                    />
                }))}
                <LabelButton admin device=device.clone()/>
                <JournalButton admin device=device.clone()/>
                {device.build.is_some().then(|| view! { <BuildButton admin id=device.id.clone()/> })}
                <ActionButton
                    text=Signal::stored("Забути".to_string())
                    dangerous=true
                    on_click=AsyncAction::new(move |()| {
                        admin.forget_target.set(Some(forget_target.clone()));
                        admin.forget_open.set(true);
                        async move { ActionResult::Success }
                    })
                />
            </div>

            {device.pending_key.then(|| view! {
                <div class="admin-card-msg"><KeyAlarm admin=admin device=device.clone()/></div>
            })}

            {message.map(|(tone, text)| view! {
                <div class="admin-card-msg">
                    <Banner tone=tone text=Signal::stored(text)/>
                </div>
            })}
        </div>
    }
}

/// The picked device's panel, or why it is not there yet.
#[component]
fn PanelArea(admin: Admin) -> impl IntoView {
    move || {
        // A device that came back with a new key cannot connect until the admin decides.
        let pending = admin.selected_id.get().and_then(|id| {
            admin
                .devices
                .get()
                .into_iter()
                .find(|d| d.id == id && d.pending_key)
        });
        if let Some(device) = pending {
            return view! {
                <div class="admin-waiting-area admin-key-area"><KeyAlarm admin=admin device=device/></div>
            }
            .into_any();
        }
        match (admin.selected_id.get(), admin.panel_online.get()) {
        (None, _) => view! {
            <div class="admin-waiting-area">
                <EmptyState
                    title="Оберіть пристрій".to_string()
                    description="Виберіть пристрій зі списку зліва, щоб відкрити його панель.".to_string()
                    compact=false
                />
            </div>
        }
            .into_any(),
        (Some(id), false) => {
            let build = admin.devices.get().into_iter().find(|d| d.id == id).and_then(|d| d.build);
            let has_build = build.is_some();
            view! {
                <div class="admin-waiting-area" class:admin-key-area=has_build>
                    <EmptyState
                        title="Сесію запитано".to_string()
                        description="Пристрій відкриє її на найближчій перевірці: за кілька хвилин, якщо ввімкнено «Чекаю пристрій», інакше до години.".to_string()
                        compact=has_build
                    />
                    {build.map(|build| view! { <BuildInfo admin of=build/> })}
                </div>
            }
            .into_any()
        }
        (Some(_), true) => view! {
            <iframe
                node_ref=admin.iframe_ref
                class="admin-iframe"
                src=admin.iframe_src
                on:load=move |_| panel::loaded(admin)
            ></iframe>
        }
            .into_any(),
    }
    }
}

/// The alarm for a device whose secret changed: accept (after a confirmation) or reject.
#[component]
fn KeyAlarm(admin: Admin, device: DeviceItem) -> impl IntoView {
    view! {
        <Banner
            tone=Tone::Error
            title="Пристрій змінив секретний ключ".to_string()
            text=Signal::stored("Якщо ви не перепрошивали пристрій, це може бути спроба несанкціонованого доступу. Приймайте новий ключ, лише якщо впевнені, що це ви його змінили.".to_string())
            actions=ViewFn::from(move || {
                let (target, id) = (device.clone(), device.id.clone());
                view! {
                    <ActionButton
                        text=Signal::stored("Прийняти ключ".to_string())
                        on_click=AsyncAction::new(move |()| {
                            admin.accept_target.set(Some(target.clone()));
                            admin.accept_open.set(true);
                            async move { ActionResult::Success }
                        })
                    />
                    <ActionButton
                        text=Signal::stored("Відхилити".to_string())
                        dangerous=true
                        on_click=AsyncAction::new(move |()| admin.settle_key(id.clone(), false))
                    />
                }
            })
        />
    }
}
