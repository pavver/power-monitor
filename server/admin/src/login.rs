//! The login screen: the password; the browser proves its work meanwhile
//! (an invisible ALTCHA widget, see index.html).

use leptos::prelude::*;
use operator_ui::prelude::*;

use crate::state::Admin;

#[component]
pub fn LoginScreen(admin: Admin) -> impl IntoView {
    view! {
        <main class="admin-main">
            <div class="admin-card">
                <h2 class="op-t-section-title">"Вхід"</h2>
                <label class="admin-label">"Пароль"</label>
                <TextField
                    value=admin.password
                    placeholder=Signal::stored("Пароль".to_string())
                    password=true
                    show_reveal=true
                    label="Пароль"
                />
                <altcha-widget challenge="/admin/api/captcha" display="invisible" auto="off"></altcha-widget>

                <div class="admin-actions">
                    <ActionButton
                        text=Signal::stored("Увійти".to_string())
                        keep_flash_icon_on_success=true
                        on_click=AsyncAction::new(move |()| admin.login())
                    />
                </div>

                {move || admin.login_error.get().map(|msg| view! {
                    <div class="admin-card-msg">
                        <Banner tone=Tone::Error text=Signal::stored(msg)/>
                    </div>
                })}
            </div>
        </main>
    }
}
