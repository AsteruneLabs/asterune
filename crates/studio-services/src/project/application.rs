use std::path::Path;

use anyhow::{Context, Result};
use asterune_build::Runtime;
use asterune_player_meta::player::VrSupport;
use serde_json::{Map, Value};

use super::ApplicationSettings;
use crate::i18n::tr;

pub const APPLICATION_FILE: &str = asterune_game_core::layout::MANIFEST_FILE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppManifest {
    pub settings: ApplicationSettings,
    pub runtime: Runtime,
}

impl AppManifest {
    pub fn new(runtime: Runtime) -> Self {
        Self {
            settings: ApplicationSettings::default(),
            runtime,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        Self::from_manifest(&value)
    }

    fn from_manifest(value: &Value) -> Result<Self> {
        let Value::Object(fields) = value else {
            anyhow::bail!("{}", tr!("project.errors.application_file_not_object"));
        };
        let runtime = fields
            .get("runtime")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("{}", asterune_build::runtime::missing_message()))?;
        let runtime: Runtime = serde_json::from_value(runtime).context("runtime")?;
        let settings: ApplicationSettings = match fields.get("app") {
            Some(app) => serde_json::from_value(app.clone()).context("app")?,
            None => ApplicationSettings::default(),
        };
        Ok(Self { settings, runtime })
    }

    pub fn to_json(&self) -> Value {
        let mut fields = Map::new();
        fields.insert(
            "runtime".into(),
            serde_json::to_value(&self.runtime).unwrap_or(Value::Null),
        );
        fields.insert(
            "app".into(),
            serde_json::to_value(&self.settings).unwrap_or(Value::Null),
        );
        Value::Object(fields)
    }

    pub fn problems(&self) -> Vec<String> {
        self.runtime
            .problems()
            .iter()
            .map(|problem| problem.to_string())
            .collect()
    }
}

pub fn new_project_runtime() -> Runtime {
    Runtime::astra(asterune_build::Preset::Full)
}

pub fn read(root: &Path) -> Result<AppManifest> {
    let path = root.join(APPLICATION_FILE);
    let bytes = asterune_platform::fs::read(&path).with_context(|| {
        tr!(
            "project.errors.application_file_missing",
            path = path.display().to_string()
        )
    })?;
    AppManifest::from_json(&bytes).with_context(|| path.display().to_string())
}

pub fn metadata(root: &Path) -> Result<asterune_player_meta::ApplicationMetadata> {
    let settings = read(root)?.settings;
    let manifest = asterune_game_core::layout::manifest::read_value(root)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Game".to_owned());
    let display_name = settings.display_name.unwrap_or_else(|| name.clone());
    Ok(asterune_player_meta::ApplicationMetadata {
        application_id: settings
            .id
            .unwrap_or_else(|| asterune_player_meta::player::derived_application_id(&display_name)),
        display_name,
        version: settings.version.unwrap_or_else(|| "1.0.0".to_owned()),
        vendor: settings.vendor,
        icon: None,
        build_id: None,
    })
}

pub fn saves_folder(root: &Path) -> Option<std::path::PathBuf> {
    let game = metadata(root).ok()?;
    Some(asterune_player_meta::directory_for(&game)?.join("saves"))
}

pub fn checked(root: &Path) -> Result<AppManifest> {
    let manifest = read(root)?;
    let problems = manifest.problems();
    if !problems.is_empty() {
        anyhow::bail!(
            "{}",
            tr!(
                "project.errors.runtime_composition_invalid",
                file = APPLICATION_FILE,
                problems = problems.join("; ")
            )
        );
    }
    Ok(manifest)
}

pub fn write(root: &Path, manifest: &AppManifest) -> Result<()> {
    let path = root.join(APPLICATION_FILE);
    let mut value: Value = asterune_platform::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(
            || serde_json::json!({ "format": asterune_game_core::layout::manifest::FORMAT }),
        );
    let Value::Object(fields) = &mut value else {
        anyhow::bail!("{}", tr!("project.errors.application_file_not_object"));
    };
    if let Value::Object(sections) = manifest.to_json() {
        fields.extend(sections);
    }
    crate::atomic_file::write(
        &path,
        asterune_game_core::layout::manifest::manifest_text(&value).as_bytes(),
    )
    .with_context(|| {
        tr!(
            "export.errors.failed_write_path",
            path = path.display().to_string()
        )
    })
}

fn edit(root: &Path, change: impl FnOnce(&mut ApplicationSettings) -> Result<()>) -> Result<()> {
    let mut manifest = read(root)?;
    change(&mut manifest.settings)?;
    write(root, &manifest)
}

pub fn set_vr(root: &Path, mode: VrSupport) -> Result<()> {
    edit(root, |settings| {
        settings.vr = mode;
        Ok(())
    })
}

pub fn set_fields(root: &Path, payload: &Value) -> Result<()> {
    edit(root, |settings| {
        for name in ["displayName", "version", "vendor", "id", "icon"] {
            let Some(given) = payload.get(name) else {
                continue;
            };
            let text = given
                .as_str()
                .with_context(|| tr!("project.errors.name_must_text", name = name))?
                .trim();
            if text.chars().count() > 200 {
                anyhow::bail!(
                    "{}",
                    tr!(
                        "project.errors.name_must_not_exceed_200_characters",
                        name = name
                    )
                );
            }
            if name == "id"
                && !text.is_empty()
                && !text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            {
                anyhow::bail!(
                    "{}",
                    tr!("project.errors.application_id_must_contain_letters_digits_dots")
                );
            }
            let value = (!text.is_empty()).then(|| text.to_owned());
            match name {
                "displayName" => settings.display_name = value,
                "version" => settings.version = value,
                "vendor" => settings.vendor = value,
                "id" => settings.id = value,
                _ => settings.icon = value,
            }
        }
        if let Some(given) = payload.get("console") {
            settings.console = given
                .as_str()
                .and_then(asterune_core_types::console_access::ConsoleAccess::parse)
                .with_context(|| tr!("project.errors.console_must_be_log_full_off"))?;
        }
        if let Some(given) = payload.get("capabilities") {
            set_capabilities(&mut settings.capabilities, given)?;
        }
        for name in [
            "localProfile",
            "localStorage",
            "verboseLog",
            "rememberWindow",
        ] {
            let Some(given) = payload.get(name) else {
                continue;
            };
            let on = given
                .as_bool()
                .with_context(|| tr!("project.errors.name_must_true_false", name = name))?;
            match name {
                "localProfile" => settings.local_profile = on,
                "localStorage" => settings.local_storage = on,
                "rememberWindow" => settings.remember_window = on,
                _ => settings.verbose_log = on,
            }
        }
        Ok(())
    })
}

fn set_capabilities(
    capabilities: &mut asterune_core_types::capabilities::Capabilities,
    edit: &Value,
) -> Result<()> {
    use asterune_core_types::capabilities::Capability;
    if let Some(allow) = edit.get("allow") {
        let allow = allow
            .as_object()
            .context("capabilities.allow must map capability keys to true or false")?;
        for (key, on) in allow {
            let capability =
                Capability::parse(key).with_context(|| format!("unknown capability {key:?}"))?;
            let on = on
                .as_bool()
                .with_context(|| format!("capabilities.allow.{key} must be true or false"))?;
            if on {
                capabilities.allowed.insert(capability);
            } else {
                capabilities.allowed.remove(&capability);
            }
        }
    }
    if let Some(hosts) = edit.get("allowedHosts") {
        let hosts = hosts
            .as_array()
            .context("capabilities.allowedHosts must be a list of host names")?;
        let mut kept = Vec::new();
        for host in hosts {
            let host = host
                .as_str()
                .context("capabilities.allowedHosts must be a list of host names")?
                .trim()
                .to_ascii_lowercase();
            if host.is_empty() {
                continue;
            }
            let bare = host.strip_prefix("*.").unwrap_or(&host);
            if bare.is_empty()
                || !bare
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
            {
                anyhow::bail!(
                    "invalid host {host:?}: expected a hostname (e.g. api.example.com or *.example.com)"
                );
            }
            if !kept.contains(&host) {
                kept.push(host);
            }
        }
        capabilities.allowed_hosts = kept;
    }
    if let Some(quota) = edit.get("fileQuota") {
        let mebibytes = quota
            .as_u64()
            .filter(|mebibytes| (1..=1024 * 1024).contains(mebibytes))
            .context("capabilities.fileQuota must be an integer >= 1 (MiB)")?;
        capabilities.file_quota = mebibytes << 20;
    }
    Ok(())
}

pub fn new_application_id(display_name: &str) -> String {
    let nanos = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let seed = format!("{display_name}{nanos}{}", asterune_platform::process_id());
    let digest = asterune_game_core::blobs::BlobHash::of(seed.as_bytes()).0;
    format!(
        "{}.{:02x}{:02x}{:02x}{:02x}",
        asterune_player_meta::player::derived_application_id(display_name),
        digest[0],
        digest[1],
        digest[2],
        digest[3]
    )
}

pub fn runtime_state(root: &Path) -> Value {
    use asterune_build::{Group, Language, Module, Preset};
    let manifest = match read(root) {
        Ok(manifest) => manifest,
        Err(error) => {
            return serde_json::json!({ "kind": "broken", "problem": format!("{error:#}") });
        }
    };
    let runtime = &manifest.runtime;
    let resolved = runtime.modules_for(None);
    let preset = runtime.preset.expansion();
    let modules: Vec<Value> = Module::ALL
        .iter()
        .copied()
        .filter(|module| module.group() != Group::Core && !module.is_language_owned())
        .map(|module| {
            let on = resolved.contains(&module);
            let needed_by: Vec<&str> = resolved
                .iter()
                .filter(|other| **other != module && other.closure().contains(&module))
                .map(|other| other.id())
                .collect();
            let language = module == Module::Astra && runtime.language == Language::Astra;
            serde_json::json!({
                "id": module.id(),
                "group": match module.group() {
                    Group::Core => "core",
                    Group::Simulation => "simulation",
                    Group::Presentation => "presentation",
                    Group::Other => "other",
                },
                "summary": module.summary(),
                "on": on,
                "inPreset": preset.contains(&module),
                "neededBy": needed_by,
                "language": language,
                "needs": module.needs().iter().map(|need| need.id()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let problems = manifest.problems();
    let digest = runtime.receipt(None).ok().map(|receipt| receipt.digest);
    serde_json::json!({
        "kind": "ready",
        "digest": digest,
        "language": runtime.language.id(),
        "gameplay": runtime.gameplay,
        "preset": runtime.preset.id(),
        "presets": Preset::ALL.iter().map(|preset| preset.id()).collect::<Vec<_>>(),
        "modules": modules,
        "added": runtime.modules.add.iter().map(|module| module.id()).collect::<Vec<_>>(),
        "removed": runtime.modules.remove.iter().map(|module| module.id()).collect::<Vec<_>>(),
        "targets": runtime.targets.keys().map(|target| target.id()).collect::<Vec<_>>(),
        "problem": (!problems.is_empty()).then(|| problems.join("; ")),
    })
}

pub fn set_runtime(root: &Path, preset: Option<&str>, module: Option<(&str, bool)>) -> Result<()> {
    use asterune_build::{Module, Preset};
    let mut manifest = read(root)?;
    let runtime = &mut manifest.runtime;
    if let Some(preset) = preset {
        runtime.preset =
            Preset::parse(preset).ok_or_else(|| anyhow::anyhow!("unknown preset {preset:?}"))?;
        let expansion = runtime.preset.expansion();
        runtime
            .modules
            .add
            .retain(|module| !expansion.contains(module));
        runtime
            .modules
            .remove
            .retain(|module| expansion.contains(module));
    }
    if let Some((id, on)) = module {
        let module = Module::parse(id).ok_or_else(|| anyhow::anyhow!("unknown module {id:?}"))?;
        let expansion = runtime.preset.expansion();
        runtime.modules.add.retain(|other| *other != module);
        runtime.modules.remove.retain(|other| *other != module);
        if on && !expansion.contains(&module) {
            runtime.modules.add.push(module);
        }
        if !on && expansion.contains(&module) {
            runtime.modules.remove.push(module);
        }
        runtime.modules.add.sort();
        runtime.modules.remove.sort();
        if !on && runtime.modules_for(None).contains(&module) {
            anyhow::bail!("cannot remove {id}: required by another enabled module");
        }
    }
    let problems = manifest.problems();
    if !problems.is_empty() {
        anyhow::bail!("{}", problems.join("; "));
    }
    write(root, &manifest)
}

pub fn make_rust(root: &Path) -> Result<()> {
    let sdk = asterune_build::native::Sdk::locate()?;
    let mut manifest = read(root)?;
    manifest.runtime =
        asterune_build::Runtime::rust(manifest.runtime.preset, RUST_PACKAGE.to_owned());
    write(root, &manifest)?;
    for (path, text) in asterune_build::native::scaffold(RUST_PACKAGE, false) {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        let text = match asterune_platform::fs::read_to_string(&path) {
            Ok(existing) if path.ends_with(".gitignore") => {
                let mut merged = existing;
                for line in text.lines() {
                    if !merged.lines().any(|have| have == line) {
                        if !merged.is_empty() && !merged.ends_with('\n') {
                            merged.push('\n');
                        }
                        merged.push_str(line);
                        merged.push('\n');
                    }
                }
                merged
            }
            _ => text,
        };
        asterune_platform::fs::write(&path, text).with_context(|| path.display().to_string())?;
    }
    let project = asterune_build::native::NativeProject::open(root)?;
    asterune_build::native::prepare(&project, &sdk)?;
    asterune_build::native::editor_settings(&project)?;
    Ok(())
}

pub const RUST_PACKAGE: &str = "game";

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_build::Preset;

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = asterune_testkit::scratch(&format!("app-id-{name}"));
        write(&root, &AppManifest::new(Runtime::astra(Preset::Standard3d))).unwrap();
        root
    }

    #[test]
    fn capability_edits_toggle_hosts_and_quota() {
        use asterune_core_types::capabilities::{Capabilities, Capability};
        let root = scratch("capabilities");
        set_fields(
            &root,
            &serde_json::json!({ "capabilities": {
                "allow": { "clientHttp": true, "rawFiles": false },
                "allowedHosts": [" API.Example.com ", "*.cdn.test", "api.example.com", ""],
                "fileQuota": 64,
            } }),
        )
        .unwrap();
        let capabilities = read(&root).unwrap().settings.capabilities;
        assert_eq!(
            capabilities,
            Capabilities::default()
                .with(Capability::ClientHttp)
                .without(Capability::RawFiles)
                .with_hosts(["api.example.com", "*.cdn.test"])
                .with_quota(64 << 20)
        );
        for refused in [
            serde_json::json!({ "capabilities": { "allow": { "everything": true } } }),
            serde_json::json!({ "capabilities": { "allowedHosts": ["https://api.test/"] } }),
            serde_json::json!({ "capabilities": { "fileQuota": 0 } }),
        ] {
            assert!(set_fields(&root, &refused).is_err(), "{refused}");
        }
        assert_eq!(read(&root).unwrap().settings.capabilities, capabilities);
    }

    #[test]
    fn default_capabilities_and_window_memory_are_not_written() {
        let root = scratch("capabilities-default");
        let text = asterune_platform::fs::read_to_string(root.join(APPLICATION_FILE)).unwrap();
        assert!(
            !text.contains("capabilities") && !text.contains("rememberWindow"),
            "{text}"
        );
        set_fields(&root, &serde_json::json!({ "rememberWindow": false })).unwrap();
        assert!(!read(&root).unwrap().settings.remember_window);
        let text = asterune_platform::fs::read_to_string(root.join(APPLICATION_FILE)).unwrap();
        assert!(text.contains("\"rememberWindow\": false"), "{text}");
    }

    #[test]
    fn generated_application_ids_are_unique_and_name_based() {
        let first = new_application_id("Tower Defense");
        assert!(first.starts_with("game.tower-defense."), "{first}");
        assert_ne!(first, new_application_id("Tower Defense"));
    }

    #[test]
    fn manifest_settings_preserve_unrelated_keys() {
        let root = asterune_testkit::scratch("app-in-manifest");
        asterune_platform::fs::write(
            root.join(APPLICATION_FILE),
            r#"{ "format": 1, "projectId": "p", "name": "Tower" }"#,
        )
        .unwrap();
        write(&root, &AppManifest::new(Runtime::astra(Preset::Standard3d))).unwrap();
        set_fields(&root, &serde_json::json!({ "id": "com.example.tower" })).unwrap();
        let text = asterune_platform::fs::read_to_string(root.join(APPLICATION_FILE)).unwrap();
        assert!(
            text.starts_with("{\n\t\"format\": 1,\n\t\"projectId\""),
            "{text}"
        );
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["name"], "Tower");
        assert_eq!(value["app"]["id"], "com.example.tower");
        assert_eq!(
            read(&root).unwrap().settings.id.as_deref(),
            Some("com.example.tower")
        );
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn field_edit_updates_only_target_setting() {
        let root = scratch("fields");
        set_vr(&root, VrSupport::Supported).unwrap();
        set_fields(
            &root,
            &serde_json::json!({ "displayName": " Tower ", "version": "1.2", "localStorage": true }),
        )
        .unwrap();
        let written = read(&root).unwrap();
        assert_eq!(written.settings.display_name.as_deref(), Some("Tower"));
        assert_eq!(written.settings.version.as_deref(), Some("1.2"));
        assert!(written.settings.local_storage);
        assert_eq!(written.settings.vr, VrSupport::Supported);
        assert_eq!(
            written.runtime,
            Runtime::astra(Preset::Standard3d),
            "the composition stays"
        );
        set_fields(
            &root,
            &serde_json::json!({ "version": "", "localStorage": false }),
        )
        .unwrap();
        let written = read(&root).unwrap();
        assert_eq!(written.settings.version, None, "an empty field is removed");
        assert!(!written.settings.local_storage);
        assert!(set_fields(&root, &serde_json::json!({ "id": "not an id!" })).is_err());
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unknown_setting_returns_error() {
        let root = scratch("unknown");
        let mut json = read(&root).unwrap().to_json();
        json["app"]["somethingNew"] = 3.into();
        asterune_platform::fs::write(root.join(APPLICATION_FILE), json.to_string()).unwrap();
        let error = format!("{:#}", read(&root).unwrap_err());
        assert!(error.contains("somethingNew"), "{error}");
        assert!(
            set_vr(&root, VrSupport::Supported).is_err(),
            "an edit never drops a field"
        );
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_runtime_section_reports_setup_instructions() {
        let root = asterune_testkit::scratch("app-id-no-runtime");
        asterune_platform::fs::write(root.join(APPLICATION_FILE), r#"{ "displayName": "Old" }"#)
            .unwrap();
        let error = format!("{:#}", read(&root).unwrap_err());
        assert!(error.contains("has no \"runtime\" section"), "{error}");
        assert!(error.contains("asterune new"), "{error}");
        asterune_platform::fs::remove_file(root.join(APPLICATION_FILE)).unwrap();
        let error = format!("{:#}", read(&root).unwrap_err());
        assert!(error.contains(APPLICATION_FILE), "{error}");
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn invalid_composition_fails_validation() {
        let root = scratch("problems");
        let mut manifest = read(&root).unwrap();
        assert!(checked(&root).is_ok());
        manifest.runtime.gameplay = Some("game".into());
        write(&root, &manifest).unwrap();
        let error = checked(&root).unwrap_err().to_string();
        assert!(error.contains("runtime.gameplay"), "{error}");
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn console_setting_omits_default_value() {
        use asterune_core_types::console_access::ConsoleAccess;
        let root = scratch("console");
        set_fields(&root, &serde_json::json!({ "console": "full" })).unwrap();
        assert_eq!(read(&root).unwrap().settings.console, ConsoleAccess::Full);
        set_fields(&root, &serde_json::json!({ "console": "log" })).unwrap();
        assert_eq!(read(&root).unwrap().settings.console, ConsoleAccess::Log);
        let raw = asterune_platform::fs::read_to_string(root.join(APPLICATION_FILE)).unwrap();
        assert!(!raw.contains("console"), "the default is left out: {raw}");
        assert!(set_fields(&root, &serde_json::json!({ "console": "loud" })).is_err());
        assert!(set_fields(&root, &serde_json::json!({ "console": 1 })).is_err());
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }
}
