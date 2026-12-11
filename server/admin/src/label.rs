//! The admin's own name and note for a device, kept on the server only.

use leptos::prelude::*;
use leptos::task::spawn_local;
use operator_ui::prelude::*;

use crate::api::{self, Reply};
use crate::model::DeviceItem;
use crate::state::Admin;

/// The admin's note under a device's name.
#[component]
pub fn Note(note: String) -> impl IntoView {
    (!note.is_empty()).then(|| view! { <p class="admin-muted admin-small admin-note">{note}</p> })
}

/// The button that opens the label form for `device`.
#[component]
pub fn LabelButton(admin: Admin, device: DeviceItem) -> impl IntoView {
    let DeviceItem {
        id, label, note, ..
    } = device;
    view! {
        <ActionButton
            text=Signal::stored("Підписати".to_string())
            on_click=AsyncAction::new(move |()| {
                admin.label_draft.set(label.clone());
                admin.note_draft.set(note.clone());
                admin.labelling.set(Some(id.clone()));
                async move { ActionResult::Success }
            })
        />
    }
}

/// The form for the device being labelled; above the list, which is
/// rebuilt at every refresh and would take the focus away.
#[component]
pub fn LabelForm(admin: Admin) -> impl IntoView {
    move || {
        let id = admin.labelling.get()?;
        let title = format!("Підпис пристрою {id}");
        Some(view! {
            <div class="admin-card admin-add admin-label-form">
                <span class="admin-devhead-title">{title}</span>
                <label class="admin-label">"Назва в адмінці"</label>
                <TextField value=admin.label_draft placeholder=Signal::stored("Дача".to_string()) label="Назва в адмінці"/>
                <label class="admin-label">"Опис"</label>
                <TextField value=admin.note_draft placeholder=Signal::stored("Щиток у гаражі, клієнт Іван".to_string()) label="Опис"/>
                <div class="admin-actions">
                    <ActionButton
                        text=Signal::stored("Зберегти".to_string())
                        on_click=AsyncAction::new(move |()| save(admin, id.clone()))
                    />
                    <ActionButton
                        text=Signal::stored("Скасувати".to_string())
                        on_click=AsyncAction::new(move |()| {
                            admin.labelling.set(None);
                            async move { ActionResult::Success }
                        })
                    />
                </div>
            </div>
        })
    }
}

async fn save(admin: Admin, id: String) -> ActionResult {
    let (label, note) = (
        admin.label_draft.get_untracked(),
        admin.note_draft.get_untracked(),
    );
    match api::post(
        &format!("/admin/devices/{id}/label"),
        &[("label", &label), ("note", &note)],
    )
    .await
    {
        Reply::Ok(_) => {
            admin.labelling.set(None);
            spawn_local(admin.refresh());
            ActionResult::Success
        }
        Reply::Login => {
            admin.show_login();
            ActionResult::Error(Some("Потрібно увійти знову".to_string()))
        }
        Reply::Failed(error) => ActionResult::Error(error),
    }
}
