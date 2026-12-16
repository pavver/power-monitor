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

/// The switches. `chosen` is `None` for all of them (a device from before
/// features), and becomes the list once the catalog is in.
#[component]
pub fn FeatureFields(chosen: RwSignal<Option<Vec<String>>>) -> impl IntoView {
    let known = RwSignal::new(Vec::<Feature>::new());
    let said = RwSignal::new(None::<(Tone, String)>);
    let ask = move || {
        let list = chosen.get_untracked().map(|list| list.join(","));
        spawn_local(async move {
            let path = match &list {
                Some(list) => format!("/admin/api/features?{}", api::form(&[("list", list)])),
                None => "/admin/api/features".to_string(),
            };
            match api::get(&path).await {
                Reply::Ok(body) => {
                    let features = catalog(&body);
                    if chosen.get_untracked().is_none() {
                        chosen.set(Some(features.iter().map(|f| f.id.clone()).collect()));
                    }
                    known.set(features);
                    said.set(Some(verdict(&body)));
                }
                Reply::Login => said.set(Some((Tone::Error, "Потрібно увійти знову".into()))),
                Reply::Failed(error) => said.set(Some((
                    Tone::Error,
                    error.unwrap_or_else(|| "Помилка".into()),
                ))),
            }
        });
    };
    ask();
    let rows = move || {
        known
            .get()
            .into_iter()
            .map(|feature| {
                let id = feature.id.clone();
                let checked = Signal::derive({
                    let id = id.clone();
                    move || chosen.get().is_some_and(|list| list.contains(&id))
                });
                let subtitle = feature
                    .group
                    .as_ref()
                    .map(|(_, title)| format!("{title}: лише одна"))
                    .unwrap_or_default();
                let title = feature.title.clone();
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
                                        let now = chosen.get_untracked().unwrap_or_default();
                                        chosen.set(Some(switch(&known.get_untracked(), &now, &id, on)));
                                        ask();
                                        async move { ActionResult::Success }
                                    })
                                    label=title.clone()
                                />
                            }
                        })
                    />
                }
            })
            .collect_view()
    };
    view! {
        <label class="admin-label">"Можливості прошивки"</label>
        {rows}
        {move || said.get().map(|(tone, text)| view! { <Banner tone text=Signal::stored(text)/> })}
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
