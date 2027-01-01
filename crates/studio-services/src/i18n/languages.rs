use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::number::Symbols;
use super::plural::Rules;

#[doc(hidden)]
pub const REGISTRY: &str =
    include_str!("../../../../engine/assets/studio/locales/_meta/languages.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    default: String,
    #[serde(default)]
    aliases: BTreeMap<String, String>,
    languages: Vec<RawLanguage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLanguage {
    code: String,
    name: String,
    native: String,
    script: String,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    fallback: Vec<String>,
    #[serde(default)]
    plural: BTreeMap<String, String>,
    #[serde(default)]
    ordinal: BTreeMap<String, String>,
    #[serde(default)]
    number: Symbols,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    pseudo: bool,
}

#[derive(Debug)]
pub struct Language {
    pub code: String,
    pub name: String,
    pub native: String,
    pub script: String,
    pub rtl: bool,
    pub fallback: Vec<String>,
    pub cardinal: Rules,
    pub ordinal: Rules,
    pub cardinal_source: BTreeMap<String, String>,
    pub ordinal_source: BTreeMap<String, String>,
    pub symbols: Symbols,
    pub date: String,
    pub pseudo: bool,
}

pub struct Registry {
    pub default: String,
    pub aliases: BTreeMap<String, String>,
    pub languages: Vec<Language>,
}

impl Registry {
    pub fn parse(source: &str) -> Result<Registry, String> {
        let raw: Raw = serde_json::from_str(source).map_err(|error| error.to_string())?;
        let mut languages = Vec::new();
        for language in raw.languages {
            let cardinal = Rules::parse(
                language
                    .plural
                    .iter()
                    .map(|(name, rule)| (name.as_str(), rule.as_str())),
            )
            .map_err(|problem| format!("{}: {problem}", language.code))?;
            let ordinal = Rules::parse(
                language
                    .ordinal
                    .iter()
                    .map(|(name, rule)| (name.as_str(), rule.as_str())),
            )
            .map_err(|problem| format!("{}: {problem}", language.code))?;
            languages.push(Language {
                rtl: language.direction.as_deref() == Some("rtl"),
                code: language.code,
                name: language.name,
                native: language.native,
                script: language.script,
                fallback: language.fallback,
                cardinal,
                ordinal,
                cardinal_source: language.plural,
                ordinal_source: language.ordinal,
                symbols: language.number,
                date: language.date.unwrap_or_else(|| "y-MM-dd HH:mm".to_owned()),
                pseudo: language.pseudo,
            });
        }
        let registry = Registry {
            default: raw.default,
            aliases: raw.aliases,
            languages,
        };
        if registry.get(&registry.default).is_none() {
            return Err(format!(
                "the default language {} is not listed",
                registry.default
            ));
        }
        Ok(registry)
    }

    pub fn get(&self, code: &str) -> Option<&Language> {
        self.languages.iter().find(|language| language.code == code)
    }

    pub fn english(&self) -> &Language {
        self.get(&self.default)
            .expect("the default language is listed")
    }

    pub fn match_tag(&self, tag: &str) -> Option<&Language> {
        let tag = normalize(tag)?;
        let parts: Vec<&str> = tag.split('-').collect();
        for end in (1..=parts.len()).rev() {
            let candidate = parts[..end].join("-");
            if let Some(language) = self.get(&candidate) {
                return Some(language);
            }
            if let Some(alias) = self.aliases.get(&candidate) {
                return self.get(alias);
            }
            if end == parts.len() && parts.len() > 2 {
                let short = format!("{}-{}", parts[0], parts[parts.len() - 1]);
                if let Some(language) = self.get(&short) {
                    return Some(language);
                }
                if let Some(alias) = self.aliases.get(&short) {
                    return self.get(alias);
                }
            }
        }
        self.languages
            .iter()
            .find(|language| language.code.split('-').next() == Some(parts[0]))
    }
}

fn normalize(tag: &str) -> Option<String> {
    let tag = tag.split(['.', '@']).next()?.trim();
    if tag.is_empty() || tag.eq_ignore_ascii_case("c") || tag.eq_ignore_ascii_case("posix") {
        return None;
    }
    let mut out = Vec::new();
    for (index, part) in tag.split(['-', '_']).enumerate() {
        if part.is_empty() {
            continue;
        }
        out.push(if index == 0 {
            part.to_ascii_lowercase()
        } else if part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            let mut script = part.to_ascii_lowercase();
            script[..1].make_ascii_uppercase();
            script
        } else if part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            part.to_ascii_uppercase()
        } else {
            part.to_owned()
        });
    }
    (!out.is_empty()).then(|| out.join("-"))
}

pub fn registry() -> &'static Registry {
    static REGISTRY_CELL: OnceLock<Registry> = OnceLock::new();
    REGISTRY_CELL.get_or_init(|| {
        Registry::parse(REGISTRY)
            .expect("locales/_meta/languages.json is a valid language registry")
    })
}
