use std::collections::BTreeMap;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, operation};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::read;

/// Locale-specific number formatting.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Symbols {
    pub decimal: String,
    pub group: String,
    pub minus: String,
    /// Percent format pattern (`#%`, `# %` or `%#`).
    pub percent: String,
    /// The size of the group nearest the decimal mark, then of every other.
    pub grouping: Vec<u64>,
    /// Digits the integer part needs past the first group before it is
    /// grouped at all.
    pub minimum_grouping: u64,
    /// The ten digits, zero first, when the language does not use 0-9.
    pub digits: Option<String>,
}

/// One language of the fallback chain, most wanted first: its messages
/// (and those under a context) and its CLDR plural rules by category.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Layer {
    pub language: String,
    pub plural: BTreeMap<String, String>,
    pub ordinal: BTreeMap<String, String>,
    pub messages: BTreeMap<String, String>,
    pub contexts: BTreeMap<String, BTreeMap<String, String>>,
}

/// A language Studio can be shown in.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Language {
    pub code: String,
    pub name: String,
    pub native: String,
    pub script: String,
    pub rtl: bool,
    pub pseudo: bool,
    /// True if the UI font supports the language's native name.
    pub renderable: bool,
    pub translated: u64,
    pub total: u64,
}

/// The interface's language as the shell reads it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct State {
    /// Goes up when translations are read again: cached messages go.
    pub generation: u64,
    /// Selected language code or `system`.
    pub preference: String,
    pub locale: String,
    pub name: String,
    pub native: String,
    pub rtl: bool,
    pub pseudo: bool,
    /// The system's language, when Studio knows it.
    pub system: Option<String>,
    pub system_tag: Option<String>,
    pub number: Symbols,
    /// The date pattern (`MMM d, y, h:mm a`).
    pub date: String,
    /// Messages the interface font cannot draw.
    pub undrawable: u64,
    pub layers: Vec<Layer>,
    pub languages: Vec<Language>,
    /// The person's own translations folder.
    pub folder: Option<String>,
    /// Errors in custom translations.
    pub problems: Vec<String>,
    /// Labels translated when the selection was read, refreshed without a
    /// document edit when the language changes (Studio's only).
    #[serde(default)]
    pub readouts: Option<Readouts>,
}

/// Translated property and insertion labels for the current selection.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Readouts {
    pub properties: Vec<Value>,
    pub insert_refused: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Folder {
    pub path: String,
}

pub(crate) static I18N: Domain<StudioHost, HostFailure> = Domain {
    name: "I18n",
    doc: "Loads translations, fallback languages, plural rules and locale-specific formats.",
    source: "crates/studio/src/host/i18n_contract.rs",
    codes: &["malformed"],
    operations: &[
        operation!("i18n.state" => "state", "The interface's language now.", () => State,
            |host: &StudioHost, (): ()| host.i18n_answer("i18n.state"), HostFailure::malformed),
        operation!("i18n.reload" => "reload", "Reloads custom translations and returns the active language.", () => State,
            |host: &StudioHost, (): ()| host.i18n_answer("i18n.reload"), HostFailure::malformed),
        operation!("i18n.folder" => "folder", "Creates and opens the custom translations folder.", () => Folder,
            |host: &StudioHost, (): ()| host.i18n_answer("i18n.folder"), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn i18n_answer<T: serde::de::DeserializeOwned>(&self, wire: &str) -> Result<T, HostFailure> {
        let answer = self
            .i18n_invoke(wire, &Value::Null)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
