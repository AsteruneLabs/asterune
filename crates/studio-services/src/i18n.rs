pub mod catalog;
pub mod extract;
pub mod languages;
pub mod message;
pub mod number;
pub mod plural;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use asterune_text as text_metrics;
use asterune_text::GuiFontFace;
use catalog::{Catalog, Key};
use languages::{Language, registry};
pub use message::{Arg, ToArg};
use serde_json::{Value, json};

use crate::settings;

pub const PREFERENCE: &str = "appearance.language";

#[doc(hidden)]
#[macro_export]
macro_rules! tr {
    ($id:literal $(,)?) => {
        $crate::i18n::translate(None, $id, &[])
    };
    ($id:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::translate(
            None,
            $id,
            &[$((stringify!($name), $crate::i18n::ToArg::to_arg(&$value))),+],
        )
    };
}
#[doc(hidden)]
pub use crate::tr;

#[allow(unused_macros)]
macro_rules! trx {
    ($context:literal, $id:literal $(,)?) => {
        $crate::i18n::translate(Some($context), $id, &[])
    };
    ($context:literal, $id:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::translate(
            Some($context),
            $id,
            &[$((stringify!($name), $crate::i18n::ToArg::to_arg(&$value))),+],
        )
    };
}
#[allow(unused_imports)]
pub(crate) use trx;

#[allow(unused_macros)]
macro_rules! mark {
    ($id:literal $(,)?) => {
        $id
    };
}
#[allow(unused_imports)]
pub(crate) use mark;

struct Layer {
    language: &'static Language,
    translations: HashMap<Key, String>,
    catalog: Catalog,
}

pub struct Active {
    pub locale: &'static Language,
    pub preference: String,
    pub system_tag: Option<String>,
    pub system: Option<&'static Language>,
    layers: Vec<Layer>,
    parsed: Mutex<HashMap<String, Option<Arc<message::Message>>>>,
    symbols: number::Symbols,
    date: String,
    pub undrawable: usize,
    pub problems: Vec<String>,
    snapshot: Arc<CatalogSnapshot>,
    shell: OnceLock<Value>,
}

struct CatalogSnapshot {
    user: Option<std::path::PathBuf>,
    system_tag: Option<String>,
    generation: u64,
    languages: OnceLock<Vec<Value>>,
    catalogs: Mutex<HashMap<String, (Catalog, Vec<String>)>>,
}

impl CatalogSnapshot {
    fn new(user: Option<std::path::PathBuf>) -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self {
            user,
            system_tag: system_tag(),
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            languages: OnceLock::new(),
            catalogs: Mutex::new(HashMap::new()),
        }
    }

    fn load(&self, code: &str) -> (Catalog, Vec<String>) {
        self.catalogs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(code.to_owned())
            .or_insert_with(|| catalog::load(code, self.user.as_deref()))
            .clone()
    }
}

#[derive(Default)]
struct ActivationCache {
    snapshot: Option<Arc<CatalogSnapshot>>,
    languages: HashMap<String, Arc<Active>>,
}

static ACTIVE: RwLock<Option<Arc<Active>>> = RwLock::new(None);

thread_local! {
    static PINNED: std::cell::RefCell<Option<Arc<Active>>> = const { std::cell::RefCell::new(None) };
    static ENGLISH_DEPTH: Cell<u32> = const { Cell::new(0) };
    static CACHE: std::cell::RefCell<ActivationCache> = std::cell::RefCell::new(ActivationCache::default());
}

static ENGLISH_ONLY: AtomicBool = AtomicBool::new(false);

fn english() -> Arc<Active> {
    static ENGLISH: OnceLock<Arc<Active>> = OnceLock::new();
    Arc::clone(ENGLISH.get_or_init(|| Arc::new(build("en", None))))
}

pub fn in_english<R>(f: impl FnOnce() -> R) -> R {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            ENGLISH_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    ENGLISH_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let _leave = Leave;
    f()
}

pub fn english_only() {
    ENGLISH_ONLY.store(true, Ordering::Relaxed);
}

pub fn current() -> Arc<Active> {
    if ENGLISH_DEPTH.with(Cell::get) > 0 {
        return english();
    }
    if let Some(pinned) = PINNED.with(|pinned| pinned.borrow().clone()) {
        return pinned;
    }
    if ENGLISH_ONLY.load(Ordering::Relaxed) {
        return english();
    }
    if let Some(active) = ACTIVE.read().unwrap_or_else(|p| p.into_inner()).clone() {
        return active;
    }
    static FIRST: Mutex<()> = Mutex::new(());
    let _first = FIRST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(active) = ACTIVE.read().unwrap_or_else(|p| p.into_inner()).clone() {
        return active;
    }
    apply_preference()
}

pub fn prepare() {
    let prepared = asterune_platform::thread::Builder::new()
        .name("prepare-language".to_owned())
        .spawn(|| {
            let active = current();
            active.shell.get_or_init(|| active.build_shell_state());
        });
    if let Err(error) = prepared {
        tracing::debug!("Failed to spawn language preload thread; loading on demand: {error}");
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn pin_for_test(code: &str) -> PinGuard {
    let active = Arc::new(build(code, None));
    PINNED.with(|pinned| *pinned.borrow_mut() = Some(active));
    PinGuard
}

#[cfg(any(test, feature = "test-support"))]
pub struct PinGuard;

#[cfg(any(test, feature = "test-support"))]
impl Drop for PinGuard {
    fn drop(&mut self) {
        PINNED.with(|pinned| *pinned.borrow_mut() = None);
    }
}

pub fn apply_preference() -> Arc<Active> {
    let preference = settings::resolved()
        .get(PREFERENCE)
        .and_then(Value::as_str)
        .unwrap_or("system")
        .to_owned();
    activate(&preference)
}

pub fn activate(preference: &str) -> Arc<Active> {
    let active = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let user = catalog::user_dir();
        if cache
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.user != user)
        {
            *cache = ActivationCache::default();
        }
        if let Some(active) = cache.languages.get(preference) {
            return Arc::clone(active);
        }
        let snapshot = Arc::clone(
            cache
                .snapshot
                .get_or_insert_with(|| Arc::new(CatalogSnapshot::new(user))),
        );
        let active = Arc::new(build_with_snapshot(preference, snapshot));
        cache
            .languages
            .insert(preference.to_owned(), Arc::clone(&active));
        active
    });
    if cfg!(any(test, feature = "test-support")) {
        PINNED.with(|pinned| *pinned.borrow_mut() = Some(Arc::clone(&active)));
    } else {
        *ACTIVE.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&active));
        text_metrics::set_han_region(han_region_for(&active));
    }
    active
}

pub fn reload_preference() -> Arc<Active> {
    CACHE.with(|cache| *cache.borrow_mut() = ActivationCache::default());
    apply_preference()
}

fn han_region_for(active: &Active) -> asterune_text::HanRegion {
    use asterune_text::HanRegion;
    HanRegion::for_language(&active.locale.code)
        .or_else(|| {
            active
                .system_tag
                .as_deref()
                .and_then(HanRegion::for_language)
        })
        .unwrap_or_default()
}

fn build(preference: &str, user: Option<&std::path::Path>) -> Active {
    build_with_snapshot(
        preference,
        Arc::new(CatalogSnapshot::new(user.map(std::path::Path::to_path_buf))),
    )
}

fn build_with_snapshot(preference: &str, snapshot: Arc<CatalogSnapshot>) -> Active {
    let registry = registry();
    let system_tag = snapshot.system_tag.clone();
    let system = system_tag
        .as_deref()
        .and_then(|tag| registry.match_tag(tag));
    let locale = match preference {
        "system" => system.unwrap_or_else(|| registry.english()),
        code => registry
            .get(code)
            .or_else(|| registry.match_tag(code))
            .unwrap_or_else(|| registry.english()),
    };
    let mut problems = Vec::new();
    let mut chain: Vec<&'static Language> = vec![locale];
    let mut at = 0;
    while at < chain.len() {
        for code in &chain[at].fallback {
            if let Some(next) = registry.get(code)
                && !chain.iter().any(|seen| std::ptr::eq(*seen, next))
            {
                chain.push(next);
            }
        }
        at += 1;
    }
    let english = registry.english();
    if !chain.iter().any(|seen| std::ptr::eq(*seen, english)) {
        chain.push(english);
    }
    let (english_catalog, english_problems) = snapshot.load(&english.code);
    problems.extend(english_problems);
    let mut layers = Vec::new();
    let mut undrawable = 0;
    for language in chain {
        let catalog = if language.pseudo {
            pseudo_catalog(&english_catalog)
        } else if std::ptr::eq(language, english) {
            english_catalog.clone()
        } else {
            let (mut catalog, found) = snapshot.load(&language.code);
            problems.extend(found);
            undrawable += keep_drawable(&mut catalog);
            catalog
        };
        layers.push(Layer {
            language,
            translations: catalog::index(&catalog),
            catalog,
        });
    }
    let marks = &locale.symbols;
    let symbols = if renderable(&format!(
        "{}{}{}{}{}",
        marks.decimal,
        marks.group,
        marks.minus,
        marks.percent,
        marks.digits.as_deref().unwrap_or_default()
    )) {
        marks.clone()
    } else {
        english.symbols.clone()
    };
    let date = if renderable(&locale.date) {
        locale.date.clone()
    } else {
        english.date.clone()
    };
    Active {
        locale,
        preference: preference.to_owned(),
        system_tag,
        system,
        layers,
        symbols,
        date,
        undrawable,
        parsed: Mutex::new(HashMap::new()),
        problems,
        snapshot,
        shell: OnceLock::new(),
    }
}

fn keep_drawable(catalog: &mut Catalog) -> usize {
    let mut dropped = 0;
    let mut keep = |text: &String| {
        let drawable = text.is_empty() || renderable(text);
        if !drawable {
            dropped += 1;
        }
        drawable
    };
    catalog.messages.retain(|_, text| keep(text));
    for messages in catalog.contexts.values_mut() {
        messages.retain(|_, text| keep(text));
    }
    dropped
}

fn pseudo_catalog(english: &Catalog) -> Catalog {
    let mut pseudo = Catalog {
        language: "en-XA".to_owned(),
        ..Catalog::default()
    };
    for (context, id, text) in english.entries() {
        let source = if text.is_empty() { id } else { text };
        let changed = match message::parse(source) {
            Ok(parsed) => message::pseudo(&parsed).to_source(),
            Err(_) => source.to_owned(),
        };
        pseudo.insert(context, id, changed);
    }
    pseudo
}

impl Active {
    fn lookup<'a>(&'a self, context: Option<&str>, id: &'a str) -> (&'a str, &'static Language) {
        let key = (context.map(str::to_owned), id.to_owned());
        for layer in &self.layers {
            if let Some(text) = layer.translations.get(&key) {
                return (text, layer.language);
            }
        }
        (id, registry().english())
    }

    pub fn translate(&self, context: Option<&str>, id: &str, args: &[(&str, Arg)]) -> String {
        let (text, language) = self.lookup(context, id);
        if args.is_empty() && !text.contains(['{', '}', '\'']) {
            return text.to_owned();
        }
        let parsed = {
            let mut cache = self.parsed.lock().unwrap_or_else(|p| p.into_inner());
            cache
                .entry(text.to_owned())
                .or_insert_with(|| message::parse(text).ok().map(Arc::new))
                .clone()
        };
        let Some(parsed) = parsed else {
            return text.to_owned();
        };
        parsed.format(
            args,
            &message::Grammar {
                cardinal: &language.cardinal,
                ordinal: &language.ordinal,
                symbols: &self.symbols,
            },
        )
    }

    pub fn shell_state(&self) -> Value {
        self.shell.get_or_init(|| self.build_shell_state()).clone()
    }

    fn build_shell_state(&self) -> Value {
        let registry = registry();
        let english = &self
            .layers
            .last()
            .expect("English is always a layer")
            .catalog;
        let layers: Vec<Value> = self
            .layers
            .iter()
            .map(|layer| {
                let mut catalog = layer.catalog.clone();
                catalog.messages.retain(|_, text| !text.is_empty());
                for messages in catalog.contexts.values_mut() {
                    messages.retain(|_, text| !text.is_empty());
                }
                catalog.contexts.retain(|_, messages| !messages.is_empty());
                json!({
                    "language": layer.language.code,
                    "plural": layer.language.cardinal_source,
                    "ordinal": layer.language.ordinal_source,
                    "messages": catalog.messages,
                    "contexts": catalog.contexts,
                })
            })
            .collect();
        let user = self.snapshot.user.as_deref();
        let languages = self.snapshot.languages.get_or_init(|| {
            let user_has_overrides = user.is_some_and(|dir| {
                asterune_platform::fs::read_dir(dir)
                    .ok()
                    .is_some_and(|mut entries| entries.next().is_some())
            });
            let cached_builtin = (!user_has_overrides).then(|| {
                cached_builtin_coverage(registry, |code| {
                    let (own, _) = self.snapshot.load(code);
                    catalog::coverage(&own, english)
                })
            });
            registry
                .languages
                .iter()
                .map(|language| {
                    let (translated, total) =
                        if language.pseudo || std::ptr::eq(language, registry.english()) {
                            let total = english.entries().count();
                            (total, total)
                        } else if let Some(coverage) = cached_builtin
                            .as_ref()
                            .and_then(|map| map.get(language.code.as_str()).copied())
                        {
                            coverage
                        } else {
                            let (own, _) = self.snapshot.load(&language.code);
                            catalog::coverage(&own, english)
                        };
                    json!({
                        "code": language.code,
                        "name": language.name,
                        "native": language.native,
                        "script": language.script,
                        "rtl": language.rtl,
                        "pseudo": language.pseudo,
                        "renderable": renderable(&language.native),
                        "translated": translated,
                        "total": total,
                    })
                })
                .collect()
        });
        json!({
            "generation": self.snapshot.generation,
            "preference": self.preference,
            "locale": self.locale.code,
            "name": self.locale.name,
            "native": self.locale.native,
            "rtl": self.locale.rtl,
            "pseudo": self.locale.pseudo,
            "system": self.system.map(|language| language.code.as_str()),
            "systemTag": self.system_tag,
            "number": self.symbols,
            "date": self.date,
            "undrawable": self.undrawable,
            "layers": layers,
            "languages": languages,
            "folder": user.map(|path| path.display().to_string()),
            "problems": self.problems,
        })
    }
}

pub fn renderable(text: &str) -> bool {
    text_metrics::face_covers(GuiFontFace::Regular, text)
}

fn cached_builtin_coverage(
    reg: &languages::Registry,
    compute: impl Fn(&str) -> (usize, usize),
) -> HashMap<String, (usize, usize)> {
    let cache_path = asterune_fs::cache::executable_key()
        .map(|key| (key, catalog::built_in_stamp()))
        .map(|(key, stamp)| format!("{key:016x}-{stamp:016x}.json"))
        .map(|name| asterune_fs::cache::dir("i18n-coverage").join(name));
    if let Some(path) = &cache_path
        && let Ok(text) = asterune_platform::fs::read_to_string(path)
        && let Ok(map) = serde_json::from_str::<HashMap<String, (usize, usize)>>(&text)
    {
        return map;
    }
    let mut map = HashMap::new();
    for language in &reg.languages {
        if !language.pseudo && !std::ptr::eq(language, reg.english()) {
            map.insert(language.code.clone(), compute(&language.code));
        }
    }
    if let Some(path) = &cache_path
        && let Some(dir) = path.parent()
        && asterune_platform::fs::create_dir_all(dir).is_ok()
        && let Ok(bytes) = serde_json::to_vec(&map)
    {
        let _ = asterune_fs::atomic::Options::default()
            .sync(false)
            .write(path, &bytes);
        asterune_fs::cache::prune(dir, path, 16);
    }
    map
}

pub fn translate(context: Option<&str>, id: &str, args: &[(&str, Arg)]) -> String {
    current().translate(context, id, args)
}

pub fn list(items: &[impl AsRef<str>], or: bool) -> String {
    <StudioPolicy as asterune_studio_document::Policy>::list(items, or)
}

pub fn sentences(parts: &[String]) -> String {
    let mut joined: Option<String> = None;
    for part in parts.iter().filter(|part| !part.is_empty()) {
        joined = Some(match joined {
            Some(first) => translate(
                None,
                "format.sentences.join",
                &[("first", Arg::from(first)), ("next", Arg::from(part))],
            ),
            None => part.clone(),
        });
    }
    joined.unwrap_or_default()
}

pub fn system_tag() -> Option<String> {
    if let Some(forced) = asterune_env::STUDIO_LANGUAGE.os() {
        return forced.into_string().ok().filter(|tag| !tag.is_empty());
    }
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    let usable = |value: String| -> Option<String> {
        let first = value.split(':').next()?.trim().to_owned();
        let bare = first.split('.').next().unwrap_or("");
        (!bare.is_empty() && bare != "C" && bare != "POSIX").then_some(first)
    };
    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(tag) = std::env::var(name).ok().and_then(usable) {
            return Some(tag);
        }
    }
    if cfg!(target_os = "macos") {
        let output = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        return text
            .split(['"', '(', ')', ',', '\n'])
            .map(str::trim)
            .find(|part| !part.is_empty())
            .map(str::to_owned);
    }
    if cfg!(target_os = "windows") {
        let output = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Control Panel\International",
                "/v",
                "LocaleName",
            ])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        return text
            .lines()
            .find(|line| line.contains("LocaleName"))
            .and_then(|line| line.split_whitespace().last())
            .map(str::to_owned);
    }
    None
}

pub fn check_catalog(language: &Language, catalog: &Catalog, english: &Catalog) -> Vec<String> {
    let mut problems = Vec::new();
    for (context, id, text) in catalog.entries() {
        let label = match context {
            Some(context) => format!("[{context}] {id:?}"),
            None => format!("{id:?}"),
        };
        let Some(source_text) = english.get(context, id) else {
            problems.push(format!(
                "{label}: English has no such message ID (obsolete)"
            ));
            continue;
        };
        if !catalog::valid_id(id) {
            problems.push(format!(
                "{label}: invalid message ID; use lowercase dotted namespaces"
            ));
        }
        if text.is_empty() {
            continue;
        }
        let source = match extract::check_source_message(source_text) {
            Ok(source) => source,
            Err(error) => {
                problems.push(format!("{label}: invalid English message: {error}"));
                continue;
            }
        };
        let translated = match message::parse(text) {
            Ok(translated) => translated,
            Err(error) => {
                problems.push(format!("{label}: {error}"));
                continue;
            }
        };
        let wanted = source.arguments();
        let found = translated.arguments();
        for lost in wanted.difference(&found) {
            problems.push(format!("{label}: the translation does not use {{{lost}}}"));
        }
        for extra in found.difference(&wanted) {
            problems.push(format!(
                "{label}: the translation reads {{{extra}}}, which is never given"
            ));
        }
        for plural in translated.plurals() {
            let rules = if plural.ordinal {
                &language.ordinal
            } else {
                &language.cardinal
            };
            let needed = rules.categories();
            for category in &needed {
                if !plural.cases.iter().any(|(have, _)| have == category) {
                    problems.push(format!(
                        "{label}: the plural of {{{}}} needs a '{category}' case in {}",
                        plural.name, language.name
                    ));
                }
            }
            for (category, _) in &plural.cases {
                if !needed.contains(category) {
                    problems.push(format!(
                        "{label}: {} has no '{category}' plural, so that case is never used",
                        language.name
                    ));
                }
            }
        }
    }
    problems
}

pub struct StudioPolicy;

impl asterune_studio_document::Policy for StudioPolicy {
    fn translate(id: &str, args: &[(&str, Arg)]) -> String {
        translate(None, id, args)
    }
    fn write_asset(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
        crate::atomic_file::write(path, bytes)
    }
    fn assets_root() -> Option<std::path::PathBuf> {
        asterune_core_types::assets::project_root()
    }
}
