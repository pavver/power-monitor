//! NVS storage for templates, automations, and live status message policies.

use std::sync::atomic::Ordering;

use autotext::automation::Automation;
use autotext::library::Library;
use autotext::status::{Live, StatusConfig};
use esp_idf_svc::nvs::{EspNvs, NvsDefault};
use power_core::texts::error::TextsError;
use power_core::texts::{self, Templates};

use super::{current, read, Settings};
use crate::locks::{held, reading, writing};

const NAMES_KEY: &str = "#names";
const N_KEY: &str = "n";
const STATUS_CFG: &str = "status_cfg";
#[cfg(feature = "telegram")]
const STATUS_LIVE: &str = "status_live";

struct TplNvsLib<'a>(&'a EspNvs<NvsDefault>);

impl Library for TplNvsLib<'_> {
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
        let Ok(Some(len)) = self.0.str_len(name) else {
            return false;
        };
        let mut buf = vec![0u8; len];
        let Ok(Some(stored)) = self.0.get_str(name, &mut buf) else {
            return false;
        };
        with(stored);
        true
    }
}

impl Settings {
    /// Loads or initializes templates, automations, and status configuration.
    pub(super) fn load_texts(
        tpl: &EspNvs<NvsDefault>,
        auto: &EspNvs<NvsDefault>,
        nvs: &EspNvs<NvsDefault>,
    ) -> anyhow::Result<(Templates, Vec<Automation>, StatusConfig)> {
        match read(tpl, NAMES_KEY, |s| Ok::<_, ()>(s.to_string())) {
            // First boot or update from old firmware: install defaults
            None => install_defaults(tpl, auto, nvs),
            Some(stored) => {
                let tmpls = Templates::from_stored(&stored);
                let n = auto.get_u32(N_KEY).ok().flatten().unwrap_or(0);
                migrate(tpl, auto, nvs, &tmpls, n)?;
                let autos = read_automations(tpl, auto, &tmpls, n);
                let status_config = read(nvs, STATUS_CFG, texts::status_config_from_form)
                    .unwrap_or_else(texts::default_status_config);
                Ok((tmpls, autos, status_config))
            }
        }
    }

    /// List of registered template names.
    pub fn templates(&self) -> Vec<String> {
        reading(&self.templates).names().to_vec()
    }

    /// Reads a template's text by name from NVS, if present.
    pub fn template(&self, name: &str) -> Option<String> {
        let tpl = held(&self.tpl);
        let len = tpl.str_len(name).ok().flatten()?;
        let mut buf = vec![0u8; len];
        tpl.get_str(name, &mut buf)
            .ok()
            .flatten()
            .map(|s| s.to_string())
    }

    /// Checks whether a template name exists.
    pub fn has_template(&self, name: &str) -> bool {
        reading(&self.templates).contains(name)
    }

    /// Validates and saves a template to NVS.
    pub fn save_template(&self, name: &str, text: &str) -> anyhow::Result<Result<(), TextsError>> {
        if let Err(e) = texts::check_template(name, text, self) {
            return Ok(Err(e));
        }
        let mut tmpls = writing(&self.templates);
        if !tmpls.contains(name) {
            // Stored first, then held: a write that fails changes nothing.
            let mut grown = tmpls.clone();
            if let Err(e) = grown.add(name) {
                return Ok(Err(e));
            }
            let tpl = held(&self.tpl);
            tpl.set_str(name, text)?;
            tpl.set_str(NAMES_KEY, &grown.to_stored())?;
            *tmpls = grown;
        } else {
            let tpl = held(&self.tpl);
            tpl.set_str(name, text)?;
        }
        Ok(Ok(()))
    }

    /// Deletes a template from NVS after checking that no other template or automation calls it.
    pub fn delete_template(&self, name: &str) -> anyhow::Result<Result<(), TextsError>> {
        let tmpls = reading(&self.templates);
        if !tmpls.contains(name) {
            return Ok(Err(TextsError::TemplateNotFound(name.to_string())));
        }
        // Read each template text once to check callers
        let mut loaded: Vec<(String, String)> = Vec::with_capacity(tmpls.names().len());
        for n in tmpls.names() {
            if let Some(text) = self.template(n) {
                loaded.push((n.clone(), text));
            }
        }
        let tpl_refs: Vec<(&str, &str)> = loaded
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        let autos = reading(&self.automations);
        if let Err(e) = texts::check_delete_template(name, tpl_refs, &*autos) {
            return Ok(Err(e));
        }
        drop(autos);
        drop(tmpls);

        let mut tmpls = writing(&self.templates);
        let mut shrunk = tmpls.clone();
        shrunk.remove(name);
        let tpl = held(&self.tpl);
        tpl.set_str(NAMES_KEY, &shrunk.to_stored())?;
        *tmpls = shrunk;
        // The list of names says what exists: a text left behind is unread.
        if let Err(error) = tpl.remove(name) {
            log::warn!("texts: the deleted template's text stays in NVS: {error}");
        }
        Ok(Ok(()))
    }

    /// Returns the current automations list.
    pub fn automations(&self) -> Vec<Automation> {
        current(&self.automations)
    }

    /// Returns the current automations and generation counter.
    #[cfg(feature = "telegram")]
    pub fn automations_with_gen(&self) -> (Vec<Automation>, u32) {
        // The generation first: a change between the two reads shows as a
        // new generation on the next call (`change_automations` counts it
        // while it holds the list).
        let generation = self.auto_generation.load(Ordering::Acquire);
        (current(&self.automations), generation)
    }

    /// Parses and saves an automation (updating an existing index or adding a new rule).
    pub fn save_automation(
        &self,
        index: Option<usize>,
        form: &str,
    ) -> anyhow::Result<Result<(), TextsError>> {
        let auto = match texts::automation_from_form(form, self, &|n| self.has_template(n)) {
            Ok(a) => a,
            Err(e) => return Ok(Err(e)),
        };
        self.change_automations(|autos| texts::place_automation(autos, index, auto))
    }

    pub fn delete_automation(&self, index: usize) -> anyhow::Result<Result<(), TextsError>> {
        self.change_automations(|autos| texts::remove_automation(autos, index))
    }

    /// Changes the list and, when the change is made, stores the list,
    /// removes what is left past its end, holds the list and tells the
    /// notifier. A write that fails leaves the list held as it was.
    fn change_automations(
        &self,
        change: impl FnOnce(&mut Vec<Automation>) -> Result<(), TextsError>,
    ) -> anyhow::Result<Result<(), TextsError>> {
        let mut autos = writing(&self.automations);
        let old_count = autos.len();
        let mut changed = autos.clone();
        if let Err(e) = change(&mut changed) {
            return Ok(Err(e));
        }
        let nvs = held(&self.auto);
        // The rules, then their count: one added is read only once whole.
        for (i, a) in changed.iter().enumerate() {
            nvs.set_str(&format!("a{i}"), &texts::automation_to_form(a))?;
        }
        nvs.set_u32(N_KEY, changed.len() as u32)?;
        // The count says how many are read: one left past it is unread.
        for i in changed.len()..old_count {
            if let Err(error) = nvs.remove(&format!("a{i}")) {
                log::warn!("texts: automation a{i} past the end stays in NVS: {error}");
            }
        }
        *autos = changed;
        self.auto_generation.fetch_add(1, Ordering::Release);
        Ok(Ok(()))
    }

    /// Current live status configuration.
    pub fn status_config(&self) -> StatusConfig {
        current(&self.status_config)
    }

    /// Parses and saves the live status configuration.
    pub fn save_status_config(&self, form: &str) -> anyhow::Result<Result<(), TextsError>> {
        let cfg = match texts::status_config_from_form(form) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let form_str = texts::status_config_to_form(&cfg);
        self.write(STATUS_CFG, &form_str)?;
        *writing(&self.status_config) = cfg;
        Ok(Ok(()))
    }

    /// Last saved live status message state, if any.
    #[cfg(feature = "telegram")]
    pub fn live(&self) -> Option<Live> {
        read(&held(&self.nvs), STATUS_LIVE, texts::live_from_form)
    }

    /// Saves or clears the live status message state in NVS.
    #[cfg(feature = "telegram")]
    pub fn save_live(&self, live: Option<&Live>) -> anyhow::Result<()> {
        let nvs = held(&self.nvs);
        match live {
            Some(l) => {
                let form = texts::live_to_form(l);
                nvs.set_str(STATUS_LIVE, &form)?;
            }
            None => {
                nvs.remove(STATUS_LIVE)?;
            }
        }
        Ok(())
    }
}

impl Library for Settings {
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
        let mut buf;
        {
            let tpl = held(&self.tpl);
            let Ok(Some(len)) = tpl.str_len(name) else {
                return false;
            };
            buf = vec![0u8; len];
            if tpl.get_str(name, &mut buf).ok().flatten().is_none() {
                return false;
            }
        }
        let text = match std::ffi::CStr::from_bytes_until_nul(&buf) {
            Ok(c) => match c.to_str() {
                Ok(s) => s,
                Err(_) => return false,
            },
            Err(_) => return false,
        };
        with(text);
        true
    }
}

/// Brings what an older firmware stored up to the current variable names,
/// before anything is parsed. Writes only what changes.
fn migrate(
    tpl: &EspNvs<NvsDefault>,
    auto: &EspNvs<NvsDefault>,
    nvs: &EspNvs<NvsDefault>,
    tmpls: &Templates,
    automations: u32,
) -> anyhow::Result<()> {
    let stored =
        |store: &EspNvs<NvsDefault>, key: &str| read(store, key, |s| Ok::<_, ()>(s.to_string()));
    for name in tmpls.names() {
        if let Some(text) = stored(tpl, name).and_then(|text| texts::migrate::template(name, &text))
        {
            tpl.set_str(name, &text)?;
        }
    }
    for i in 0..automations {
        let key = format!("a{i}");
        if let Some(form) = stored(auto, &key).and_then(|form| texts::migrate::automation(&form)) {
            auto.set_str(&key, &form)?;
        }
    }
    if let Some(form) =
        stored(nvs, STATUS_CFG).and_then(|form| texts::migrate::status_config(&form))
    {
        nvs.set_str(STATUS_CFG, &form)?;
    }
    Ok(())
}

/// The default templates, automations and status policy, stored.
fn install_defaults(
    tpl: &EspNvs<NvsDefault>,
    auto: &EspNvs<NvsDefault>,
    nvs: &EspNvs<NvsDefault>,
) -> anyhow::Result<(Templates, Vec<Automation>, StatusConfig)> {
    let mut tmpls = Templates::new();
    for (name, text) in texts::default_templates() {
        tpl.set_str(name, text)?;
        tmpls
            .add(name)
            .map_err(|e| anyhow::anyhow!("default template {name}: {e:?}"))?;
    }
    tpl.set_str(NAMES_KEY, &tmpls.to_stored())?;

    let default_autos = texts::default_automations();
    auto.set_u32(N_KEY, default_autos.len() as u32)?;
    for (i, a) in default_autos.iter().enumerate() {
        let form = texts::automation_to_form(a);
        auto.set_str(&format!("a{i}"), &form)?;
    }

    let default_cfg = texts::default_status_config();
    let form = texts::status_config_to_form(&default_cfg);
    nvs.set_str(STATUS_CFG, &form)?;

    Ok((tmpls, default_autos, default_cfg))
}

/// The `n` stored automations that still read; one that does not is left
/// out.
fn read_automations(
    tpl: &EspNvs<NvsDefault>,
    auto: &EspNvs<NvsDefault>,
    tmpls: &Templates,
    n: u32,
) -> Vec<Automation> {
    let lib = TplNvsLib(tpl);
    (0..n)
        .filter_map(|i| read(auto, &format!("a{i}"), |s| Ok::<_, ()>(s.to_string())))
        .filter_map(|form| {
            texts::automation_from_form(&form, &lib, &|name| tmpls.contains(name)).ok()
        })
        .collect()
}
