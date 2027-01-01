use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::settings;

include!(concat!(env!("OUT_DIR"), "/studio_locales.rs"));

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(default)]
    pub language: String,
    #[serde(default, deserialize_with = "unique_map")]
    pub messages: BTreeMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_contexts"
    )]
    pub contexts: BTreeMap<String, BTreeMap<String, String>>,
}

impl Catalog {
    pub fn parse(source: &str) -> Result<Catalog, String> {
        serde_json::from_str(source).map_err(|error| error.to_string())
    }

    pub fn get(&self, context: Option<&str>, id: &str) -> Option<&str> {
        let found = match context {
            Some(context) => self.contexts.get(context)?.get(id),
            None => self.messages.get(id),
        };
        found.map(String::as_str).filter(|text| !text.is_empty())
    }

    pub fn insert(&mut self, context: Option<&str>, id: &str, text: String) {
        match context {
            Some(context) => {
                self.contexts
                    .entry(context.to_owned())
                    .or_default()
                    .insert(id.to_owned(), text);
            }
            None => {
                self.messages.insert(id.to_owned(), text);
            }
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = (Option<&str>, &str, &str)> {
        self.messages
            .iter()
            .map(|(id, text)| (None, id.as_str(), text.as_str()))
            .chain(self.contexts.iter().flat_map(|(context, messages)| {
                messages
                    .iter()
                    .map(move |(id, text)| (Some(context.as_str()), id.as_str(), text.as_str()))
            }))
    }

    pub fn overlay(&mut self, over: &Catalog) {
        for (context, id, text) in over.entries() {
            if !text.is_empty() {
                self.insert(context, id, text.to_owned());
            }
        }
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }
}

pub fn valid_id(id: &str) -> bool {
    let parts: Vec<_> = id.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        })
}

pub fn domain(id: &str) -> String {
    let mut parts = id.split('.');
    let feature = parts.next().unwrap_or("common");
    if feature == "settings" {
        format!("settings/{}", parts.next().unwrap_or("general"))
    } else {
        feature.to_owned()
    }
}

fn unique_map<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Unique<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("an object with unique message IDs")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut entries = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, V>()? {
                if entries.insert(key.clone(), value).is_some() {
                    return Err(serde::de::Error::custom(format!("duplicate key {key:?}")));
                }
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

fn unique_contexts<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, BTreeMap<String, String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    struct Messages(#[serde(deserialize_with = "unique_map")] BTreeMap<String, String>);
    unique_map::<D, Messages>(deserializer).map(|contexts| {
        contexts
            .into_iter()
            .map(|(name, messages)| (name, messages.0))
            .collect()
    })
}

fn fragment(source: &str, code: &str, namespace: Option<&str>) -> Result<Catalog, String> {
    let catalog = Catalog::parse(source)?;
    if catalog.language != code {
        return Err(format!(
            "expected language {code:?}, found {:?}",
            catalog.language
        ));
    }
    for (_, id, _) in catalog.entries() {
        if !valid_id(id) {
            return Err(format!(
                "invalid message ID {id:?}: use lowercase dotted namespaces"
            ));
        }
        if let Some(namespace) = namespace
            && !id.starts_with(&format!("{namespace}."))
        {
            return Err(format!("{id:?} does not belong to namespace {namespace:?}"));
        }
    }
    Ok(catalog)
}

fn merge(into: &mut Catalog, fragment: Catalog) -> Result<(), String> {
    for (context, id, _) in fragment.entries() {
        let exists = match context {
            Some(context) => into
                .contexts
                .get(context)
                .is_some_and(|entries| entries.contains_key(id)),
            None => into.messages.contains_key(id),
        };
        if exists {
            return Err(format!("duplicate message ID {id:?} across feature files"));
        }
    }
    for (context, id, text) in fragment.entries() {
        into.insert(context, id, text.to_owned());
    }
    Ok(())
}

pub(super) fn built_in_stamp() -> u64 {
    LIVE.map_or(0, |root| stamp(Path::new(root)))
}

pub(super) fn stamp(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    for file in catalog_files(root).unwrap_or_default() {
        let info = asterune_platform::fs::metadata(&file).ok();
        info.map(|info| (info.len(), info.modified().ok()))
            .hash(&mut hasher);
        file.hash(&mut hasher);
    }
    hasher.finish()
}

pub fn built_in(code: &str) -> Option<Catalog> {
    static CATALOGS: OnceLock<HashMap<&'static str, OnceLock<Catalog>>> = OnceLock::new();
    let catalogs = CATALOGS.get_or_init(|| {
        BUILT_IN
            .iter()
            .map(|(code, _)| (*code, OnceLock::new()))
            .collect()
    });
    let cached = catalogs.get(code)?;
    Some(
        cached
            .get_or_init(|| {
                if let Some(root) = LIVE {
                    let (catalog, problems) = read_directory(&Path::new(root).join(code), code);
                    assert!(problems.is_empty(), "{}", problems.join("\n"));
                    return catalog;
                }
                let (_, files) = BUILT_IN
                    .iter()
                    .find(|(candidate, _)| *candidate == code)
                    .unwrap();
                let mut catalog = Catalog {
                    language: code.to_owned(),
                    ..Catalog::default()
                };
                for (namespace, source) in *files {
                    let entry = fragment(source, code, Some(namespace))
                        .and_then(|entry| merge(&mut catalog, entry));
                    if let Err(error) = entry {
                        panic!(
                            "locales/{code}/{}.json: {error}",
                            namespace.replace('.', "/")
                        );
                    }
                }
                catalog
            })
            .clone(),
    )
}

pub fn read_directory(path: &Path, code: &str) -> (Catalog, Vec<String>) {
    let mut catalog = Catalog {
        language: code.to_owned(),
        ..Catalog::default()
    };
    let mut problems = Vec::new();
    let files = match catalog_files(path) {
        Ok(files) => files,
        Err(error) => return (catalog, vec![format!("{}: {error}", path.display())]),
    };
    for file in files {
        let namespace = file
            .strip_prefix(path)
            .unwrap()
            .with_extension("")
            .to_string_lossy()
            .replace(['/', '\\'], ".");
        let result = asterune_platform::fs::read_to_string(&file)
            .map_err(|error| error.to_string())
            .and_then(|source| fragment(&source, code, Some(&namespace)))
            .and_then(|entry| merge(&mut catalog, entry));
        if let Err(error) = result {
            problems.push(format!("{}: {error}", file.display()));
        }
    }
    (catalog, problems)
}

pub(crate) fn catalog_files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in asterune_platform::fs::read_dir(root)? {
        let path = entry?.path();
        if asterune_platform::fs::is_dir(&path) {
            files.extend(catalog_files(&path)?);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

pub fn user_dir() -> Option<PathBuf> {
    if let Some(dir) = asterune_env::STUDIO_LOCALES.os() {
        let dir = PathBuf::from(dir);
        return (!dir.as_os_str().is_empty()).then_some(dir);
    }
    settings::location()?
        .parent()
        .map(|parent| parent.join("locales"))
}

pub fn load(code: &str, user: Option<&Path>) -> (Catalog, Vec<String>) {
    let catalog = built_in(code).unwrap_or_else(|| Catalog {
        language: code.to_owned(),
        ..Catalog::default()
    });
    with_overrides(catalog, user)
}

pub fn with_overrides(mut catalog: Catalog, user: Option<&Path>) -> (Catalog, Vec<String>) {
    let code = catalog.language.clone();
    let mut problems = Vec::new();
    if let Some(user) = user {
        let path = user.join(format!("{code}.json"));
        match asterune_platform::fs::read_to_string(&path) {
            Ok(source) => match fragment(&source, &code, None) {
                Ok(own) => catalog.overlay(&own),
                Err(error) => problems.push(format!("{}: {error}", path.display())),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => problems.push(format!("{}: {error}", path.display())),
        }
        let folder = user.join(&code);
        if asterune_platform::fs::exists(&folder) {
            let (own, found) = read_directory(&folder, &code);
            catalog.overlay(&own);
            problems.extend(found);
        }
    }
    (catalog, problems)
}

pub fn coverage(catalog: &Catalog, english: &Catalog) -> (usize, usize) {
    let total = english.entries().count();
    let translated = english
        .entries()
        .filter(|(context, id, _)| catalog.get(*context, id).is_some())
        .count();
    (translated, total)
}

pub type Key = (Option<String>, String);

pub fn index(catalog: &Catalog) -> HashMap<Key, String> {
    catalog
        .entries()
        .filter(|(_, _, text)| !text.is_empty())
        .map(|(context, id, text)| ((context.map(str::to_owned), id.to_owned()), text.to_owned()))
        .collect()
}
