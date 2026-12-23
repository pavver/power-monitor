//! Builds the Operator UI part of the device page from the design system
//! itself (github.com/pavver/operator-design-system, the rev in Cargo.toml):
//! the stylesheet of exactly the components the page uses, their markup as
//! `<template>`s rendered by Leptos on the host, the icons and motion timings.
//! The page's own script gives the markup its behaviour.
//!
//! cargo run --manifest-path ui-bundle/Cargo.toml            writes firmware/ui/index.html
//! cargo run --manifest-path ui-bundle/Cargo.toml -- --check fails if it is out of date

use std::{fs, path::PathBuf, process::ExitCode};

use leptos::prelude::*;
use operator_ui::prelude::*;
use operator_ui::tokens::{Icon as IconData, dim, icons, motion};

/// Every component the page uses: its Cargo feature (in Cargo.toml) and a
/// class only its markup has. A component the page does not use fails the
/// build, so its CSS never reaches the flash.
const COMPONENTS: &[(&str, &str)] = &[
    ("action-button", "op-btn"),
    ("icon-button", "op-icon-btn"),
    ("text-field", "op-field"),
    ("list-item", "op-list-row"),
    ("switch", "op-switch"),
    ("checkbox", "op-checkbox"),
    ("dropdown-menu", "op-dropdown"),
    ("linear-progress", "op-progress"),
    ("property-list", "op-prop-label"),
];

/// The icons the page draws, by the name its script uses.
const ICONS: &[(&str, IconData)] = &[
    ("add", icons::ADD),
    ("back", icons::ARROW_BACK),
    ("check", icons::CHECK),
    ("chevronRight", icons::CHEVRON_RIGHT),
    ("close", icons::CLOSE),
    ("dropDown", icons::ARROW_DROP_DOWN),
    ("edit", icons::EDIT),
    ("eye", icons::VISIBILITY),
    ("eyeOff", icons::VISIBILITY_OFF),
    ("lock", icons::LOCK),
];

const BEGIN: &str = "<!-- operator-ui:begin (ui-bundle writes this part, do not edit) -->";
const END: &str = "<!-- operator-ui:end -->";

fn templates() -> Vec<(&'static str, String)> {
    let no_op = || AsyncAction::new(|()| async { ActionResult::Success });
    vec![
        (
            "action-button",
            view! { <ActionButton text=Signal::stored("-".to_string()) on_click=no_op()/> }.to_html(),
        ),
        ("pending", view! { <PendingIndicator/> }.to_html()),
        (
            // Every slot filled: the page drops the ones a row does not have.
            "list-item",
            view! {
                <ListItem
                    title="-"
                    subtitle=Signal::stored("-".to_string())
                    leading=ViewFn::from(|| view! { <i></i> })
                    trailing=ViewFn::from(|| view! { <i></i> })
                    on_click=Callback::new(|()| ())
                />
            }
            .to_html(),
        ),
        (
            "switch",
            view! { <AsyncSwitch checked=false on_toggle=AsyncAction::new(|_: bool| async { ActionResult::Success })/> }.to_html(),
        ),
        (
            "checkbox",
            view! {
                <AsyncCheckbox
                    checked=false
                    text=Signal::stored("-".to_string())
                    on_change=AsyncAction::new(|_: bool| async { ActionResult::Success })
                />
            }
            .to_html(),
        ),
        (
            // Closed: the page builds the option layer (Popover) itself.
            "dropdown-menu",
            view! { <DropdownMenu options=vec!["-".to_string()] selected=RwSignal::new("-".to_string())/> }.to_html(),
        ),
        (
            "linear-progress",
            view! { <LinearProgress value=Signal::stored(0.0) show_value=true/> }.to_html(),
        ),
        (
            "property-list",
            view! { <PropertyList><Property label="-" value=Signal::stored("-".to_string())/></PropertyList> }.to_html(),
        ),
        (
            "text-field",
            view! { <TextField value=RwSignal::new(String::new()) placeholder="" password=true show_reveal=true/> }.to_html(),
        ),
        // Beside a 10 DU field (row_standard), not the default 8 DU.
        ("icon-button", view! { <IconButton icon=icons::CLOSE size=dim::ROW_STANDARD on_click=Callback::new(|()| ())/> }.to_html()),
        (
            "action-button-danger",
            view! { <ActionButton text=Signal::stored("-".to_string()) dangerous=true on_click=no_op()/> }
                .to_html(),
        ),
    ]
}

fn stylesheet() -> Result<String, String> {
    let root = view! { <ThemeRoot><span></span></ThemeRoot> }.to_html();
    let css = root
        .split_once("<style>")
        .and_then(|(_, rest)| rest.split_once("</style>"))
        .map(|(css, _)| css)
        .ok_or("ThemeRoot rendered no stylesheet")?;
    Ok(minify(css))
}

/// Drops comments and the whitespace CSS does not need.
fn minify(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    let words: Vec<&str> = out.split_whitespace().collect();
    let mut packed = words.join(" ");
    for token in ["{", "}", ";", ",", ">"] {
        packed = packed
            .replace(&format!(" {token}"), token)
            .replace(&format!("{token} "), token);
    }
    // ": " only after a property name: selectors keep `a :hover` apart.
    packed.replace(";}", "}")
}

/// Leptos's hydration markers (`<!>` and comments such as `<!--<() />-->`)
/// mean nothing to a page without Leptos.
fn clean(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html.replace("<!>", "");
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .split_once("-->")
            .map_or(String::new(), |(_, after)| after.to_string());
    }
    out + &rest
}

fn bundle() -> Result<String, String> {
    let mut out = format!("{BEGIN}\n<style>{}</style>\n", stylesheet()?);
    for (name, html) in templates() {
        out += &format!("<template id=\"op-{name}\">{}</template>\n", clean(&html));
    }
    let icons: Vec<String> = ICONS
        .iter()
        .map(|(name, icon)| format!("{name}:{:?}", icon.paths.join("")))
        .collect();
    out += &format!(
        "<script>const OP={{icons:{{{}}},motion:{{resultFade:{},resultHold:{},flashIcon:{},flashTail:{},pendingDelay:{},rippleGrow:330,rippleFade:220}}}};</script>\n{END}",
        icons.join(","),
        motion::RESULT_FADE_MS,
        motion::RESULT_HOLD_MS,
        motion::LOCAL_FLASH_ICON_MS,
        motion::LOCAL_FLASH_TAIL_MS,
        motion::PENDING_INDICATOR_DELAY_MS,
    );
    Ok(out)
}

/// The features Cargo.toml turns on must be COMPONENTS, no more, no less.
fn check_features(manifest: &str) -> Result<(), String> {
    let list = manifest
        .split_once("operator-ui = {")
        .and_then(|(_, rest)| rest.split_once("features = ["))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .ok_or("Cargo.toml: no operator-ui features")?;
    let mut enabled: Vec<&str> = list
        .split(',')
        .map(|f| f.trim().trim_matches('"'))
        .filter(|f| !f.is_empty())
        .collect();
    let mut wanted: Vec<&str> = COMPONENTS.iter().map(|(feature, _)| *feature).collect();
    enabled.sort_unstable();
    wanted.sort_unstable();
    if enabled == wanted {
        Ok(())
    } else {
        Err(format!(
            "Cargo.toml features {enabled:?} differ from COMPONENTS {wanted:?}"
        ))
    }
}

/// Each component's own class must appear in the page outside the bundle.
fn check_used(page_without_bundle: &str) -> Result<(), String> {
    let unused: Vec<&str> = COMPONENTS
        .iter()
        .filter(|(_, class)| !page_without_bundle.contains(class))
        .map(|(feature, _)| *feature)
        .collect();
    if unused.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the page does not use {unused:?}: drop them from COMPONENTS and Cargo.toml"
        ))
    }
}

/// `page` with its bundle part made anew; the page must use every component.
fn with_fresh_bundle(page: &str) -> Result<String, String> {
    let (head, rest) = page
        .split_once(BEGIN)
        .ok_or("index.html: no operator-ui:begin marker")?;
    let (_, tail) = rest
        .split_once(END)
        .ok_or("index.html: no operator-ui:end marker")?;
    check_used(&format!("{head}{tail}"))?;
    Ok(format!("{head}{}{tail}", bundle()?))
}

fn run() -> Result<(), String> {
    any_spawner::Executor::init_futures_executor().map_err(|e| e.to_string())?;
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let page_path = here.join("../firmware/ui/index.html");
    let manifest = fs::read_to_string(here.join("Cargo.toml")).map_err(|e| e.to_string())?;
    check_features(&manifest)?;

    let page = fs::read_to_string(&page_path).map_err(|e| e.to_string())?;
    let fresh = with_fresh_bundle(&page)?;
    if std::env::args().any(|a| a == "--check") {
        if fresh != page {
            return Err("firmware/ui/index.html is out of date: cargo run --manifest-path ui-bundle/Cargo.toml".into());
        }
    } else if fresh != page {
        fs::write(&page_path, fresh).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ui-bundle: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minify_keeps_rules_and_drops_comments() {
        assert_eq!(
            minify("/* x */\n.a > .b ,\n.c {\n  color : red ;\n}\n"),
            ".a>.b,.c{color : red}"
        );
    }

    #[test]
    fn clean_drops_leptos_markers() {
        assert_eq!(clean("<a><!>b<!--<() />--></a><!---->"), "<a>b</a>");
    }

    #[test]
    fn a_feature_outside_components_fails() {
        let manifest =
            "operator-ui = { git = \"x\", features = [\n  \"action-button\",\n  \"chip\",\n] }";
        assert!(check_features(manifest).is_err());
    }

    #[test]
    fn an_unused_component_fails() {
        assert!(check_used("<div class=\"x\"></div>").is_err());
        let all: String = COMPONENTS
            .iter()
            .map(|(_, class)| format!("<i class=\"{class}\"></i>"))
            .collect();
        assert!(check_used(&all).is_ok());
        assert!(check_used(&all.replacen(COMPONENTS[0].1, "x", 1)).is_err());
    }

    #[test]
    fn the_crates_own_features_are_the_components() {
        assert_eq!(check_features(include_str!("../Cargo.toml")), Ok(()));
    }

    #[test]
    fn the_page_in_the_repo_carries_the_bundle_built_now() {
        any_spawner::Executor::init_futures_executor().unwrap();
        let page = include_str!("../../firmware/ui/index.html");
        let fresh = with_fresh_bundle(page).unwrap();
        assert!(fresh.contains("<template id=\"op-action-button\">"));
        assert!(fresh.contains(".op-btn"));
        assert_eq!(fresh, page, "run ui-bundle to bring index.html up to date");
    }
}
