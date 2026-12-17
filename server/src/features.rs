//! The features a build may have, for the admin's form: the catalog, and
//! whether a choice of them is allowed and fits (power_core::features).

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use power_core::features::{Budget, Set, BASE_COST, CATALOG};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::App;

pub(crate) fn routes(router: Router<App>) -> Router<App> {
    router.route("/admin/api/features", get(show))
}

#[derive(Deserialize)]
struct Choice {
    /// Comma-separated; left out: all of them.
    list: Option<String>,
}

async fn show(
    State(app): State<App>,
    headers: HeaderMap,
    Query(choice): Query<Choice>,
) -> Response {
    if !app.is_admin(&headers) {
        return crate::admin::login_first();
    }
    Json(view(choice.list.as_deref())).into_response()
}

/// The catalog, and the choice `list` checked: its error, or the budget
/// once every part of it is measured.
fn view(list: Option<&str>) -> Value {
    let features: Vec<Value> = CATALOG
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "title": f.title,
                "group": f.group.map(|g| json!({"id": g.id(), "title": g.title()})),
            })
        })
        .collect();
    let chosen = list.map_or_else(|| Ok(Set::full()), Set::parse);
    let (list, error, budget) = match chosen {
        Ok(set) => {
            let budget = Budget::of(&set, BASE_COST).map(|b| {
                json!({
                    "flash_kb": b.flash_kb, "flash_limit_kb": b.flash_limit_kb,
                    "heap_kb": b.heap_kb, "heap_limit_kb": b.heap_limit_kb,
                    "fits": b.fits(),
                })
            });
            (Some(set.list()), None, budget)
        }
        Err(e) => (None, Some(e.to_string()), None),
    };
    json!({ "features": features, "list": list, "error": error, "budget": budget })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_sees_the_catalog_and_whether_a_choice_is_allowed() {
        let all = view(None);
        let ids: Vec<&str> = all["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            [
                "telegram",
                "mqtt",
                "remote",
                "bms-jk",
                "bms-ant",
                "bms-felicity",
                "bms-ant-ttl",
                "bms-jk-rs485",
                "bms-felicity-rs485",
                "bms-wired-auto",
                "bms-probe",
                "inverter-deye-3p",
                "inverter-deye-1p",
                "inverter-anenji-6k",
                "inverter-anenji-11k",
                "inverter-probe",
                "inverter-auto"
            ]
        );
        assert_eq!(all["features"][3]["group"]["id"], "bms");
        assert_eq!(all["features"][0]["group"], Value::Null);
        assert_eq!(all["list"], "telegram,mqtt,remote,bms-jk");
        assert_eq!(all["error"], Value::Null);
        assert_eq!(view(Some("bms-jk,mqtt"))["list"], "mqtt,bms-jk");
        let wrong = view(Some("nope"));
        assert_eq!(wrong["list"], Value::Null);
        assert!(wrong["error"].as_str().unwrap().contains("nope"));
    }
}
