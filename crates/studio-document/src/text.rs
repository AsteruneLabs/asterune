use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::Result;
pub use asterune_message::{Arg, ToArg};
use asterune_message::{message, number, plural};

pub trait Policy: 'static {
    fn translate(id: &str, args: &[(&str, Arg)]) -> String;

    fn assets_root() -> Option<PathBuf> {
        None
    }

    fn write_asset(path: &Path, bytes: &[u8]) -> Result<()> {
        asterune_fs::atomic::write(path, bytes)?;
        Ok(())
    }

    fn list(items: &[impl AsRef<str>], or: bool) -> String {
        let item = |index: usize| Arg::from(items[index].as_ref());
        match items.len() {
            0 => String::new(),
            1 => items[0].as_ref().to_owned(),
            2 => {
                let id = if or {
                    "format.list.or_pair"
                } else {
                    "format.list.and_pair"
                };
                Self::translate(id, &[("first", item(0)), ("last", item(1))])
            }
            count => {
                let mut joined = items[0].as_ref().to_owned();
                for index in 1..count - 1 {
                    joined = Self::translate(
                        "format.list.separator",
                        &[("start", Arg::from(joined)), ("next", item(index))],
                    );
                }
                let id = if or {
                    "format.list.or_end"
                } else {
                    "format.list.and_end"
                };
                Self::translate(
                    id,
                    &[("start", Arg::from(joined)), ("last", item(count - 1))],
                )
            }
        }
    }
}

macro_rules! tr {
    ($policy:ty, $id:literal $(,)?) => {
        <$policy as $crate::text::Policy>::translate($id, &[])
    };
    ($policy:ty, $id:literal, $($name:ident = $value:expr),+ $(,)?) => {
        <$policy as $crate::text::Policy>::translate(
            $id,
            &[$((stringify!($name), $crate::text::ToArg::to_arg(&$value))),+],
        )
    };
}
pub(crate) use tr;

pub struct English;

include!(concat!(env!("OUT_DIR"), "/english.rs"));

struct EnglishCatalog {
    messages: HashMap<String, String>,
    cardinal: plural::Rules,
    ordinal: plural::Rules,
    symbols: number::Symbols,
}

fn english_sources() -> Vec<Cow<'static, str>> {
    let Some(folder) = LIVE else {
        return ENGLISH
            .iter()
            .map(|source| Cow::Borrowed(*source))
            .collect();
    };
    let read = || -> std::io::Result<Vec<Cow<'static, str>>> {
        let mut sources = Vec::new();
        for entry in asterune_platform::fs::read_dir(folder)? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                sources.push(Cow::Owned(asterune_platform::fs::read_to_string(path)?));
            }
        }
        Ok(sources)
    };
    read().unwrap_or_else(|error| panic!("reading the English catalogs in {folder}: {error}"))
}

fn english() -> &'static EnglishCatalog {
    static CATALOG: OnceLock<EnglishCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut messages = HashMap::new();
        for source in english_sources() {
            let catalog: serde_json::Value =
                serde_json::from_str(&source).expect("valid English catalog");
            for (id, text) in catalog["messages"].as_object().expect("catalog messages") {
                assert!(
                    messages
                        .insert(id.clone(), text.as_str().expect("message text").to_owned())
                        .is_none(),
                    "duplicate English message {id}"
                );
            }
        }
        let registry: serde_json::Value = serde_json::from_str(include_str!(
            "../../../engine/assets/studio/locales/_meta/languages.json"
        ))
        .expect("language registry");
        let language = registry["languages"]
            .as_array()
            .expect("languages")
            .iter()
            .find(|language| language["code"] == "en")
            .expect("English language");
        let rules = |key: &str| {
            let empty = serde_json::Map::new();
            let rules = language[key].as_object().unwrap_or(&empty);
            plural::Rules::parse(
                rules
                    .iter()
                    .map(|(name, rule)| (name.as_str(), rule.as_str().expect("plural rule"))),
            )
            .expect("valid English rules")
        };
        EnglishCatalog {
            messages,
            cardinal: rules("plural"),
            ordinal: rules("ordinal"),
            symbols: serde_json::from_value(language["number"].clone()).expect("English symbols"),
        }
    })
}

impl Policy for English {
    fn translate(id: &str, args: &[(&str, Arg)]) -> String {
        let catalog = english();
        let Some(source) = catalog.messages.get(id) else {
            return id.to_owned();
        };
        message::parse(source)
            .expect("valid English message")
            .format(
                args,
                &message::Grammar {
                    cardinal: &catalog.cardinal,
                    ordinal: &catalog.ordinal,
                    symbols: &catalog.symbols,
                },
            )
    }
}
