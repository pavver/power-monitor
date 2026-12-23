//! What a build has: a switch for each feature, at most one of a group,
//! with what the server says of the choice (/admin/api/features).

use leptos::prelude::*;
use leptos::task::spawn_local;
use operator_ui::prelude::*;
use serde_json::Value;

use crate::api::{self, Reply};

/// A feature as the catalog gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub id: String,
    pub title: String,
    /// The group's id and title: at most one of a group.
    pub group: Option<(String, String)>,
}

/// The catalog's features, from the server's answer.
pub fn catalog(body: &Value) -> Vec<Feature> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    body.get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(Feature {
                id: text(f, "id")?,
                title: text(f, "title")?,
                group: f
                    .get("group")
                    .and_then(|g| Some((text(g, "id")?, text(g, "title")?))),
            })
        })
        .collect()
}

/// `chosen` with `id` switched `on`: switching one of a group on switches
/// the rest of its group off. Kept in catalog order.
pub fn switch(catalog: &[Feature], chosen: &[String], id: &str, on: bool) -> Vec<String> {
    let group = |id: &str| {
        catalog
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.group.clone())
    };
    let rival = |other: &str| on && group(id).is_some() && group(other) == group(id);
    catalog
        .iter()
        .map(|f| f.id.as_str())
        .filter(|&f| {
            if f == id {
                on
            } else {
                chosen.iter().any(|c| c == f) && !rival(f)
            }
        })
        .map(str::to_string)
        .collect()
}

/// What the server said of a choice, in words: its error, the budget, or
/// that it is not measured yet.
pub fn verdict(body: &Value) -> (Tone, String) {
    if let Some(error) = body.get("error").and_then(Value::as_str) {
        return (Tone::Error, error.to_string());
    }
    let Some(budget) = body.get("budget").filter(|b| !b.is_null()) else {
        return (
            Tone::Info,
            "Розмір і пам'ять цього набору ще не виміряно".to_string(),
        );
    };
    let kb = |key: &str| budget.get(key).and_then(Value::as_u64).unwrap_or(0);
    let words = format!(
        "Прошивка {} з {} КБ, пам'ять {} з {} КБ",
        kb("flash_kb"),
        kb("flash_limit_kb"),
        kb("heap_kb"),
        kb("heap_limit_kb")
    );
    if budget.get("fits").and_then(Value::as_bool) == Some(true) {
        (Tone::Success, words)
    } else {
        (Tone::Error, format!("Забагато: {words}"))
    }
}

/// The path that asks the server about `list`; `None`: all of them.
pub fn path(list: Option<&[String]>) -> String {
    match list {
        Some(list) => format!(
            "/admin/api/features?{}",
            power_core::form::encode(&[("list", &list.join(","))])
        ),
        None => "/admin/api/features".to_string(),
    }
}

/// `chosen`, or every feature of the catalog when nothing was chosen yet.
pub fn or_all(chosen: Option<Vec<String>>, catalog: &[Feature]) -> Vec<String> {
    chosen.unwrap_or_else(|| catalog.iter().map(|f| f.id.clone()).collect())
}

/// The catalog in a reply, if it came, and what to say.
pub fn answer(reply: Reply) -> (Option<Vec<Feature>>, (Tone, String)) {
    match reply {
        Reply::Ok(body) => (Some(catalog(&body)), verdict(&body)),
        Reply::Login => (None, (Tone::Error, "Потрібно увійти знову".into())),
        Reply::Failed(error) => (
            None,
            (Tone::Error, error.unwrap_or_else(|| "Помилка".into())),
        ),
    }
}

/// The form's features: the chosen ones, the catalog, and what the server
/// said of the choice.
#[derive(Clone, Copy)]
struct Choice {
    /// `None`: all of them, until the catalog is in.
    chosen: RwSignal<Option<Vec<String>>>,
    known: RwSignal<Vec<Feature>>,
    said: RwSignal<Option<(Tone, String)>>,
}

impl Choice {
    /// Asks the server about the choice as it stands.
    fn ask(self) {
        let path = path(self.chosen.get_untracked().as_deref());
        spawn_local(async move { self.heard(api::get(&path).await) });
    }

    fn heard(self, reply: Reply) {
        let (features, said) = answer(reply);
        if let Some(features) = features {
            let chosen = or_all(self.chosen.get_untracked(), &features);
            self.chosen.set(Some(chosen));
            self.known.set(features);
        }
        self.said.set(Some(said));
    }

    fn switch(self, id: &str, on: bool) {
        let now = self.chosen.get_untracked().unwrap_or_default();
        self.chosen
            .set(Some(switch(&self.known.get_untracked(), &now, id, on)));
        self.ask();
    }
}

/// The switches. `chosen` is `None` for all of them (a device from before
/// features), and becomes the list once the catalog is in.
#[component]
pub fn FeatureFields(chosen: RwSignal<Option<Vec<String>>>) -> impl IntoView {
    let choice = Choice {
        chosen,
        known: RwSignal::new(Vec::new()),
        said: RwSignal::new(None),
    };
    choice.ask();
    view! {
        <label class="admin-label">"Можливості прошивки"</label>
        {move || choice.known.get().into_iter().map(|feature| view! { <FeatureRow choice feature/> }).collect_view()}
        {move || choice.said.get().map(|(tone, text)| view! { <Banner tone text=Signal::stored(text)/> })}
    }
}

/// One feature's switch; one of a group says so.
#[component]
fn FeatureRow(choice: Choice, feature: Feature) -> impl IntoView {
    let Feature { id, title, group } = feature;
    let subtitle = group
        .map(|(_, group)| format!("{group}: лише одна"))
        .unwrap_or_default();
    let checked = Signal::derive({
        let id = id.clone();
        move || choice.chosen.get().is_some_and(|list| list.contains(&id))
    });
    view! {
        <ListItem
            title=Signal::stored(title.clone())
            subtitle=Signal::stored(subtitle)
            trailing=ViewFn::from(move || {
                let id = id.clone();
                view! {
                    <AsyncSwitch
                        checked
                        on_toggle=AsyncAction::new(move |on: bool| {
                            choice.switch(&id, on);
                            async move { ActionResult::Success }
                        })
                        label=title.clone()
                    />
                }
            })
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn known() -> Vec<Feature> {
        catalog(&json!({"features": [
            {"id": "telegram", "title": "Telegram", "group": null},
            {"id": "bms-jk", "title": "JK", "group": {"id": "bms", "title": "BMS"}},
            {"id": "bms-ant", "title": "ANT", "group": {"id": "bms", "title": "BMS"}},
        ]}))
    }

    #[test]
    fn the_catalog_comes_with_its_groups() {
        let known = known();
        assert_eq!(known.len(), 3);
        assert_eq!(known[0].group, None);
        assert_eq!(known[1].group, Some(("bms".into(), "BMS".into())));
        assert!(catalog(&json!({})).is_empty());
    }

    #[test]
    fn one_of_a_group_switches_the_others_off_and_the_order_is_the_catalogs() {
        let known = known();
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let jk = switch(&known, &list(&["telegram"]), "bms-jk", true);
        assert_eq!(jk, list(&["telegram", "bms-jk"]));
        assert_eq!(
            switch(&known, &jk, "bms-ant", true),
            list(&["telegram", "bms-ant"])
        );
        assert_eq!(switch(&known, &jk, "telegram", false), list(&["bms-jk"]));
        assert_eq!(
            switch(&known, &list(&["bms-jk"]), "telegram", true),
            list(&["telegram", "bms-jk"])
        );
        assert_eq!(switch(&known, &jk, "bms-ant", false), jk);
    }

    #[test]
    fn a_reply_brings_the_catalog_or_says_what_went_wrong() {
        let (features, said) = answer(Reply::Ok(json!({"features": [
            {"id": "mqtt", "title": "MQTT", "group": null}
        ], "budget": null})));
        assert_eq!(features.map(|f| f[0].id.clone()), Some("mqtt".to_string()));
        assert_eq!(said.0, Tone::Info);
        assert_eq!(
            answer(Reply::Login),
            (None, (Tone::Error, "Потрібно увійти знову".into()))
        );
        assert_eq!(answer(Reply::Failed(None)).1 .1, "Помилка");
        assert_eq!(answer(Reply::Failed(Some("ні".into()))).1 .1, "ні");
    }

    #[test]
    fn a_device_from_before_features_has_them_all_and_a_choice_stays() {
        assert_eq!(or_all(None, &known()), ["telegram", "bms-jk", "bms-ant"]);
        assert_eq!(or_all(Some(vec![]), &known()), Vec::<String>::new());
    }

    #[test]
    fn all_of_them_are_asked_about_without_a_list() {
        assert_eq!(path(None), "/admin/api/features");
        let list = ["telegram".to_string(), "bms-jk".to_string()];
        assert_eq!(
            path(Some(&list)),
            "/admin/api/features?list=telegram%2Cbms-jk"
        );
        assert_eq!(path(Some(&[])), "/admin/api/features?list=");
    }

    #[test]
    fn the_verdict_is_the_error_the_budget_or_unmeasured() {
        assert_eq!(verdict(&json!({"error": "ні"})), (Tone::Error, "ні".into()));
        assert_eq!(verdict(&json!({"budget": null})).0, Tone::Info);
        let fits = json!({"budget": {"flash_kb": 1000, "flash_limit_kb": 1856, "heap_kb": 50, "heap_limit_kb": 120, "fits": true}});
        assert_eq!(
            verdict(&fits),
            (
                Tone::Success,
                "Прошивка 1000 з 1856 КБ, пам'ять 50 з 120 КБ".into()
            )
        );
        let over = json!({"budget": {"fits": false}});
        assert!(verdict(&over).1.starts_with("Забагато"));
    }
}
