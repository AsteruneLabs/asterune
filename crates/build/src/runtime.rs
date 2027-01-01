use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::modules::{Group, Module};
use crate::presets::Preset;

pub const FORMAT: u32 = 1;

pub const MISSING: &str = "has no \"runtime\" section, which says what language the game is \
     written in and which engine modules it is built from. Add one, e.g. \
     \"runtime\": { \"format\": 1, \"sdk\": \"<sdk>\", \"language\": \"astra\", \"preset\": \"standard-3d\" } \
     (a new project gets one from `asterune new` or Studio's New project)";

pub fn sdk() -> &'static str {
    static SDK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SDK.get_or_init(|| asterune_version::BUILD.sdk().to_string())
}

pub fn missing_message() -> String {
    MISSING.replace("<sdk>", sdk())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    Astra,
}

impl Language {
    pub const fn id(self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::Astra => "astra",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    Client,
    Server,
    Offline,
    Desktop,
    Linux,
    Windows,
    Macos,
    Android,
}

impl Target {
    pub const ALL: &'static [Target] = &[
        Target::Client,
        Target::Server,
        Target::Offline,
        Target::Desktop,
        Target::Linux,
        Target::Windows,
        Target::Macos,
        Target::Android,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Target::Client => "client",
            Target::Server => "server",
            Target::Offline => "offline",
            Target::Desktop => "desktop",
            Target::Linux => "linux",
            Target::Windows => "windows",
            Target::Macos => "macos",
            Target::Android => "android",
        }
    }

    pub fn parse(id: &str) -> Option<Target> {
        Target::ALL.iter().copied().find(|target| target.id() == id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleEdits {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<Module>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<Module>,
}

impl ModuleEdits {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetRuntime {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits: Option<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    #[serde(default, skip_serializing_if = "ModuleEdits::is_empty")]
    pub modules: ModuleEdits,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Runtime {
    pub format: u32,
    pub sdk: String,
    pub language: Language,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gameplay: Option<String>,
    pub preset: Preset,
    #[serde(default, skip_serializing_if = "ModuleEdits::is_empty")]
    pub modules: ModuleEdits,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub targets: BTreeMap<Target, TargetRuntime>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shaders: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub at: String,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.message)
    }
}

impl Runtime {
    pub fn astra(preset: Preset) -> Self {
        Self {
            format: FORMAT,
            sdk: sdk().to_owned(),
            language: Language::Astra,
            gameplay: None,
            preset,
            modules: ModuleEdits::default(),
            targets: BTreeMap::new(),
            shaders: BTreeMap::new(),
        }
    }

    pub fn rust(preset: Preset, package: impl Into<String>) -> Self {
        Self {
            language: Language::Rust,
            gameplay: Some(package.into()),
            ..Self::astra(preset)
        }
    }

    pub fn preset_for(&self, target: Option<Target>) -> Preset {
        self.inheritance(target)
            .iter()
            .rev()
            .find_map(|target| self.targets.get(target).and_then(|section| section.preset))
            .unwrap_or(self.preset)
    }

    fn inheritance(&self, target: Option<Target>) -> Vec<Target> {
        let mut chain = Vec::new();
        let mut next = target;
        while let Some(current) = next {
            if chain.contains(&current) {
                break;
            }
            chain.push(current);
            next = self
                .targets
                .get(&current)
                .and_then(|section| section.inherits);
        }
        chain.reverse();
        chain
    }

    pub fn connects(&self, target: Option<Target>) -> bool {
        self.language == Language::Astra
            || self
                .inheritance(target)
                .iter()
                .any(|target| matches!(target, Target::Client | Target::Server))
    }

    pub fn modules_for(&self, target: Option<Target>) -> Vec<Module> {
        self.modules_connecting(target, self.connects(target))
    }

    pub fn modules_connecting(&self, target: Option<Target>, connects: bool) -> Vec<Module> {
        let chain = self.inheritance(target);
        let mut modules: Vec<Module> = self.preset_for(target).members();
        let mut apply = |edits: &ModuleEdits| {
            modules.retain(|module| !edits.remove.contains(module));
            for module in &edits.add {
                if !modules.contains(module) {
                    modules.push(*module);
                }
            }
        };
        apply(&self.modules);
        for target in &chain {
            if let Some(section) = self.targets.get(target) {
                apply(&section.modules);
            }
        }
        if self.language == Language::Astra {
            modules.extend([Module::Astra, Module::AstraShell]);
        }
        if connects {
            modules.push(Module::NetUdp);
        }
        modules.extend(
            Module::ALL
                .iter()
                .copied()
                .filter(|module| module.group() == Group::Core),
        );
        let mut closed: Vec<Module> = Vec::new();
        let close = |module: Module, closed: &mut Vec<Module>| {
            for needed in module.closure() {
                if !closed.contains(&needed) {
                    closed.push(needed);
                }
            }
        };
        for module in modules {
            close(module, &mut closed);
        }
        if closed.contains(&Module::Render) && !closed.contains(&Module::AstraShell) {
            close(Module::NativeShell, &mut closed);
        }
        closed.sort();
        closed
    }

    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem = |at: String, message: String| problems.push(Problem { at, message });
        if self.format != FORMAT {
            problem(
                "runtime.format".into(),
                format!(
                    "format {} is not this SDK's ({FORMAT}); convert the project to format {FORMAT}",
                    self.format
                ),
            );
        }
        if self.sdk != sdk() {
            problem(
                "runtime.sdk".into(),
                format!(
                    "the project is for SDK {:?}, and this is SDK {:?}; set \"sdk\": {:?} once the project is converted to it",
                    self.sdk,
                    sdk(),
                    sdk()
                ),
            );
        }
        match (self.language, self.gameplay.as_deref()) {
            (Language::Rust, None) => problem(
                "runtime.gameplay".into(),
                "a Rust game names its gameplay package, e.g. \"gameplay\": \"game\"".into(),
            ),
            (Language::Rust, Some(package)) if !is_package_name(package) => problem(
                "runtime.gameplay".into(),
                format!("{package:?} is not a Cargo package name (letters, digits, '-' and '_')"),
            ),
            (Language::Astra, Some(_)) => problem(
                "runtime.gameplay".into(),
                "an Astra game has no gameplay package; remove \"gameplay\" or set \"language\": \"rust\"".into(),
            ),
            _ => {}
        }
        edit_problems(
            "runtime.modules",
            &self.modules,
            self.language,
            &mut problem,
        );
        for (target, section) in &self.targets {
            let at = format!("runtime.targets.{}", target.id());
            edit_problems(
                &format!("{at}.modules"),
                &section.modules,
                self.language,
                &mut problem,
            );
            if let Some(parent) = section.inherits {
                let mut seen = vec![*target];
                let mut next = Some(parent);
                while let Some(current) = next {
                    if seen.contains(&current) {
                        problem(
                            format!("{at}.inherits"),
                            format!(
                                "inheriting {:?} comes back to {:?}",
                                parent.id(),
                                target.id()
                            ),
                        );
                        break;
                    }
                    seen.push(current);
                    next = self
                        .targets
                        .get(&current)
                        .and_then(|section| section.inherits);
                }
            }
        }
        for (target, section) in &self.targets {
            if !self.connects(Some(*target)) || self.language == Language::Astra {
                continue;
            }
            for (index, module) in section.modules.remove.iter().enumerate() {
                if matches!(module, Module::Net | Module::NetUdp) {
                    problem(
                        format!("runtime.targets.{}.modules.remove[{index}]", target.id()),
                        format!(
                            "the {} role connects through {module}; it cannot be removed (an offline build has none)",
                            target.id()
                        ),
                    );
                }
            }
        }
        for (at, edits, target) in
            std::iter::once(("runtime.modules".to_owned(), &self.modules, None)).chain(
                self.targets.iter().map(|(target, section)| {
                    (
                        format!("runtime.targets.{}.modules", target.id()),
                        &section.modules,
                        Some(*target),
                    )
                }),
            )
        {
            let carried = self.modules_for(target);
            for (index, module) in edits.remove.iter().enumerate() {
                if carried.contains(module) {
                    let by: Vec<&str> = carried
                        .iter()
                        .filter(|other| *other != module && other.needs().contains(module))
                        .map(|other| other.id())
                        .collect();
                    let shell = by
                        .iter()
                        .any(|other| matches!(*other, "native-shell" | "astra-shell"));
                    if *module == Module::Ui && shell {
                        problem(
                            format!("{at}.remove[{index}]"),
                            "ui is needed by the shell every build that draws carries (its menu, \
                             loading screen and console draw GUI); a game with no GUI at all is a \
                             headless one (\"preset\": \"headless\")"
                                .to_owned(),
                        );
                    } else if !by.is_empty() {
                        problem(
                            format!("{at}.remove[{index}]"),
                            format!("{module} is needed by {}; remove those too", by.join(", ")),
                        );
                    }
                }
            }
        }
        for (id, path) in &self.shaders {
            let at = format!("runtime.shaders.{id:?}");
            if !id.strip_prefix("builtin://").is_some_and(|name| {
                !name.is_empty()
                    && name.split('/').all(|part| {
                        !part.is_empty()
                            && part.chars().all(|c| {
                                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
                            })
                    })
            }) {
                problem(
                    at.clone(),
                    "a shader ID is builtin:// and a lower-case path, e.g. \"builtin://post/tonemap\"".into(),
                );
            }
            if path.starts_with('/')
                || path.contains('\\')
                || path.split('/').any(|part| part == ".." || part.is_empty())
                || !path.ends_with(".wgsl")
            {
                problem(
                    at,
                    format!(
                        "{path:?} is not a .wgsl file inside the project (a relative path with '/')"
                    ),
                );
            }
        }
        problems
    }
}

fn edit_problems(
    at: &str,
    edits: &ModuleEdits,
    language: Language,
    problem: &mut impl FnMut(String, String),
) {
    for (list, modules) in [("add", &edits.add), ("remove", &edits.remove)] {
        for (index, module) in modules.iter().enumerate() {
            let at = format!("{at}.{list}[{index}]");
            if modules[..index].contains(module) {
                problem(at.clone(), format!("{module} is listed twice"));
            }
            if module.is_language_owned() && language == Language::Astra {
                problem(
                    at.clone(),
                    format!("{module} comes with \"language\": \"astra\" and is never listed"),
                );
            }
        }
    }
    for (index, module) in edits.remove.iter().enumerate() {
        let at = format!("{at}.remove[{index}]");
        if edits.add.contains(module) {
            problem(at.clone(), format!("{module} is both added and removed"));
        }
        if module.group() == Group::Core {
            problem(
                at.clone(),
                format!("{module} is in every build and cannot be removed"),
            );
        }
        if *module == Module::Astra && language == Language::Astra {
            problem(at, "an Astra game cannot remove astra; set \"language\": \"rust\" for a game without the VM".into());
        }
    }
    for (index, module) in edits.add.iter().enumerate() {
        if module.group() == Group::Core {
            problem(
                format!("{at}.add[{index}]"),
                format!("{module} is in every build; remove it from \"add\""),
            );
        }
    }
}

fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

macro_rules! by_id {
    ($type:ty, $what:literal, $all:expr) => {
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.id())
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let id = String::deserialize(deserializer)?;
                <$type>::parse(&id).ok_or_else(|| {
                    let known: Vec<&str> = $all.iter().map(|item| item.id()).collect();
                    serde::de::Error::custom(format!(
                        concat!("unknown ", $what, " {:?}; the ", $what, "s are {}"),
                        id,
                        known.join(", ")
                    ))
                })
            }
        }
    };
}

by_id!(Module, "module", Module::ALL);
by_id!(Preset, "preset", Preset::ALL);
by_id!(Target, "target", Target::ALL);

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: serde_json::Value) -> Result<Runtime, serde_json::Error> {
        serde_json::from_value(json)
    }

    fn base() -> serde_json::Value {
        serde_json::json!({ "format": 1, "sdk": sdk(), "language": "astra", "preset": "standard-3d" })
    }

    #[test]
    fn unknown_name_error_lists_valid_names() {
        let mut json = base();
        json["preset"] = "compatibility".into();
        let error = parse(json).unwrap_err().to_string();
        assert!(
            error.contains("unknown preset \"compatibility\""),
            "{error}"
        );
        assert!(error.contains("standard-3d"), "{error}");

        let mut json = base();
        json["modules"] = serde_json::json!({ "add": ["raytracing"] });
        assert!(
            parse(json)
                .unwrap_err()
                .to_string()
                .contains("unknown module \"raytracing\"")
        );

        let mut json = base();
        json["targets"] = serde_json::json!({ "playstation": {} });
        assert!(
            parse(json)
                .unwrap_err()
                .to_string()
                .contains("unknown target")
        );

        let mut json = base();
        json["moduels"] = serde_json::json!({});
        assert!(
            parse(json)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
    }

    fn problems(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<String> {
        let mut json = base();
        edit(&mut json);
        parse(json)
            .unwrap()
            .problems()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn missing_field_is_error() {
        for field in ["format", "sdk", "language", "preset"] {
            let mut json = base();
            json.as_object_mut().unwrap().remove(field);
            assert!(parse(json).is_err(), "{field} is optional");
        }
    }

    #[test]
    fn gameplay_must_match_language() {
        let found = problems(|json| json["language"] = "rust".into());
        assert!(
            found[0].starts_with("runtime.gameplay: a Rust game names"),
            "{found:?}"
        );
        let found = problems(|json| json["gameplay"] = "game".into());
        assert!(
            found[0].contains("an Astra game has no gameplay package"),
            "{found:?}"
        );
        let found = problems(|json| {
            json["language"] = "rust".into();
            json["gameplay"] = "../evil".into();
        });
        assert!(found[0].contains("not a Cargo package name"), "{found:?}");
    }

    #[test]
    fn astra_module_required_only_for_astra_games() {
        let found = problems(|json| json["modules"] = serde_json::json!({ "remove": ["astra"] }));
        assert!(found[0].contains("cannot remove astra"), "{found:?}");
        let found = problems(|json| {
            json["language"] = "rust".into();
            json["gameplay"] = "game".into();
            json["modules"] = serde_json::json!({ "add": ["astra"] });
        });
        assert!(found.is_empty(), "{found:?}");
        let found =
            problems(|json| json["modules"] = serde_json::json!({ "add": ["astra-shell"] }));
        assert!(
            found[0].contains("comes with \"language\": \"astra\""),
            "{found:?}"
        );
    }

    #[test]
    fn network_roles_require_transport() {
        let rust = Runtime::rust(Preset::Full, "game");
        assert!(
            rust.modules_for(Some(Target::Client))
                .contains(&Module::NetUdp)
        );
        assert!(
            rust.modules_for(Some(Target::Server))
                .contains(&Module::NetUdp)
        );
        assert!(
            !rust
                .modules_for(Some(Target::Offline))
                .contains(&Module::NetUdp)
        );
        assert_eq!(
            rust.explain(Module::NetUdp, Some(Target::Client))
                .unwrap()
                .reason,
            crate::Reason::Role
        );
        assert!(
            Runtime::astra(Preset::Full)
                .modules_for(None)
                .contains(&Module::NetUdp)
        );
        let found = problems(|json| {
            json["language"] = "rust".into();
            json["gameplay"] = "game".into();
            json["targets"] =
                serde_json::json!({ "client": { "modules": { "remove": ["net-udp"] } } });
        });
        assert!(
            found[0].contains("the client role connects through net-udp"),
            "{found:?}"
        );
        let found = problems(|json| {
            json["language"] = "rust".into();
            json["gameplay"] = "game".into();
            json["targets"] =
                serde_json::json!({ "offline": { "modules": { "remove": ["net-udp"] } } });
        });
        assert!(
            found.is_empty(),
            "an offline build may say it has none: {found:?}"
        );

        let mut manifest = base();
        manifest["language"] = "rust".into();
        manifest["gameplay"] = "game".into();
        manifest["targets"] = serde_json::json!({ "android": { "inherits": "client" } });
        let runtime = parse(manifest).unwrap();
        assert!(runtime.problems().is_empty(), "{:?}", runtime.problems());
        assert!(
            runtime
                .modules_for(Some(Target::Android))
                .contains(&Module::NetUdp)
        );
    }

    #[test]
    fn core_modules_are_immutable_and_lists_disjoint() {
        let found = problems(|json| json["modules"] = serde_json::json!({ "remove": ["scene"] }));
        assert!(found[0].contains("cannot be removed"), "{found:?}");
        let found = problems(|json| {
            json["modules"] = serde_json::json!({ "add": ["audio", "audio"], "remove": ["audio"] })
        });
        assert!(
            found.iter().any(|p| p.contains("listed twice")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("both added and removed")),
            "{found:?}"
        );
    }

    #[test]
    fn manifest_rejects_other_sdk_version_and_format() {
        let found = problems(|json| json["sdk"] = "2025.4".into());
        assert!(found[0].starts_with("runtime.sdk:"), "{found:?}");
        let found = problems(|json| json["format"] = 2.into());
        assert!(found[0].starts_with("runtime.format:"), "{found:?}");
    }

    #[test]
    fn inheritance_cycle_is_rejected() {
        let found = problems(|json| {
            json["targets"] = serde_json::json!({
                "client": { "inherits": "android" },
                "android": { "inherits": "client" }
            })
        });
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("comes back"), "{found:?}");
    }

    #[test]
    fn shader_overrides_name_builtin_and_project_file() {
        let found = problems(|json| {
            json["shaders"] = serde_json::json!({
                "post/tonemap": "shaders/tonemap.wgsl",
                "builtin://lighting": "../outside.wgsl",
                "builtin://materials/wood": "shaders/wood.wgsl"
            })
        });
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn build_includes_preset_edits_and_dependencies() {
        use crate::Module::*;
        let mut runtime = super::Runtime::rust(Preset::Headless, "game");
        let modules = runtime.modules_for(None);
        assert!(modules.contains(&Entities) && modules.contains(&PhysicsRapier));
        assert!(!modules.contains(&Audio), "headless has no audio");
        assert!(
            !modules.contains(&Astra),
            "a Rust game has no VM unless it adds one"
        );
        runtime.preset = Preset::Basic3d;
        assert!(runtime.modules_for(None).contains(&Audio));
        runtime.modules.remove.push(Audio);
        runtime.modules.add.push(AstraShell);
        let modules = runtime.modules_for(None);
        assert!(!modules.contains(&Audio), "removed");
        assert!(
            modules.contains(&AstraShell) && modules.contains(&Astra) && modules.contains(&Ui),
            "an added module brings what it needs"
        );
        assert!(runtime.problems().is_empty(), "{:?}", runtime.problems());
        runtime.targets.insert(
            Target::Android,
            TargetRuntime {
                inherits: None,
                preset: Some(Preset::Headless),
                modules: ModuleEdits {
                    add: vec![Audio],
                    remove: Vec::new(),
                },
            },
        );
        let android = runtime.modules_for(Some(Target::Android));
        assert!(
            android.contains(&Audio),
            "the target's own add comes after the project's remove"
        );
        assert!(
            !android.contains(&Render3dBasic),
            "its preset, not the project's"
        );
        let astra = super::Runtime::astra(Preset::Headless).modules_for(None);
        assert!(astra.contains(&Astra) && astra.contains(&AstraShell));
    }

    #[test]
    fn removal_rejects_required_module() {
        let found = problems(|json| {
            json["preset"] = "full".into();
            json["modules"] = serde_json::json!({ "remove": ["physics-rapier"] });
        });
        assert!(
            found.iter().any(|problem| problem.contains("is needed by")),
            "{found:?}"
        );
    }
}
