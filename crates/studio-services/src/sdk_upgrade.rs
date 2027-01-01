use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_build::MANIFEST_FILE;
use asterune_game_core::layout::SCENES_DIRECTORY;
use asterune_game_core::layout::references::json_files;
use asterune_game_core::serialize::json::{Json, parse, print};
use asterune_version::{BUILD, Sdk};
use serde_json::Value;

pub struct Migration {
    pub to: Sdk,
    pub summary: &'static str,
    pub run: fn(&Path) -> Result<Vec<String>>,
}

pub const OLDEST: Sdk = Sdk {
    year: 26,
    release: 1,
};

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        to: Sdk {
            year: 26,
            release: 2,
        },
        summary: "Water now uses a separate Object. The upgrade removes legacy water properties from Terrain",
        run: remove_terrain_water,
    },
    Migration {
        to: Sdk {
            year: 26,
            release: 2,
        },
        summary: "Hex colors on Renderable and EntitySpawner are now interpreted in sRGB. Existing values are converted to preserve their appearance.",
        run: rewrite_linear_hex_colors,
    },
];

fn rewrite_linear_hex_colors(root: &Path) -> Result<Vec<String>> {
    let mut changed = Vec::new();
    for directory in [SCENES_DIRECTORY, "Shared", "Server", "Client"] {
        for file in json_files(root, directory) {
            let path = root.join(&file);
            let text = asterune_platform::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let Ok(mut node) = parse(&text) else {
                continue;
            };
            let rewritten = with_picked_hex_colors(&mut node);
            if rewritten > 0 {
                asterune_platform::fs::write(&path, print(&node))
                    .with_context(|| format!("writing {}", path.display()))?;
                changed.push(format!("{file}: {rewritten} hex colors rewritten"));
            }
        }
    }
    Ok(changed)
}

fn with_picked_hex_colors(node: &mut Json) -> usize {
    match node {
        Json::Array(items) => items.iter_mut().map(with_picked_hex_colors).sum(),
        Json::Object(members) => {
            let mut rewritten = 0;
            for member in members {
                if matches!(member.key.as_str(), "@Renderable" | "@EntitySpawner")
                    && let Json::Object(fields) = &mut member.value
                {
                    for field in fields.iter_mut().filter(|field| field.key == "Color") {
                        let picked = field.value.as_str().and_then(picked_hex);
                        if let Some(hex) = picked
                            && field.value.as_str() != Some(&hex)
                        {
                            field.value = Json::String(hex);
                            rewritten += 1;
                        }
                    }
                } else {
                    rewritten += with_picked_hex_colors(&mut member.value);
                }
            }
            rewritten
        }
        _ => 0,
    }
}

fn picked_hex(hex: &str) -> Option<String> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let code = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = code.to_be_bytes().map(|channel| {
        asterune_game_core::color::linear_channel_to_srgb_u8(f32::from(channel) / 255.0)
    });
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

fn remove_terrain_water(root: &Path) -> Result<Vec<String>> {
    let mut changed = Vec::new();
    for file in json_files(root, SCENES_DIRECTORY) {
        let path = root.join(&file);
        let text = asterune_platform::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let Ok(mut node) = parse(&text) else {
            continue;
        };
        let removed = without_terrain_water(&mut node);
        if removed > 0 {
            asterune_platform::fs::write(&path, print(&node))
                .with_context(|| format!("writing {}", path.display()))?;
            changed.push(format!("{file}: {removed} old water properties removed"));
        }
    }
    Ok(changed)
}

fn without_terrain_water(node: &mut Json) -> usize {
    let terrain = node.get("class").and_then(Json::as_str) == Some("Terrain");
    let Json::Object(members) = node else {
        return 0;
    };
    let mut removed = 0;
    for member in members.iter_mut() {
        match (member.key.as_str(), &mut member.value) {
            ("properties", Json::Object(properties)) if terrain => {
                let before = properties.len();
                properties.retain(|property| !property.key.starts_with("Water"));
                removed += before - properties.len();
            }
            ("children", Json::Array(children)) => {
                removed += children
                    .iter_mut()
                    .map(without_terrain_water)
                    .sum::<usize>();
            }
            _ => {}
        }
    }
    if removed > 0 {
        members.retain(|member| {
            member.key != "properties"
                || !matches!(&member.value, Json::Object(left) if left.is_empty())
        });
    }
    removed
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Current,
    Older { from: Sdk },
    TooOld { from: Sdk },
    Newer { needs: Sdk },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub from: Sdk,
    pub to: Sdk,
    pub steps: Vec<String>,
    pub rust: bool,
    pub committed: bool,
    pub backup: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upgraded {
    pub backup: Option<PathBuf>,
    pub changed: Vec<String>,
}

fn manifest(root: &Path) -> Result<Value> {
    let path = root.join(MANIFEST_FILE);
    let text = asterune_platform::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

pub fn project_sdk(root: &Path) -> Option<Sdk> {
    manifest(root).ok()?["runtime"]["sdk"]
        .as_str()?
        .parse()
        .ok()
}

pub fn standing(root: &Path) -> Standing {
    standing_of(project_sdk(root), BUILD.sdk())
}

fn standing_of(project: Option<Sdk>, here: Sdk) -> Standing {
    match project {
        None => Standing::Current,
        Some(sdk) if sdk == here => Standing::Current,
        Some(sdk) if sdk > here => Standing::Newer { needs: sdk },
        Some(sdk) if sdk < OLDEST => Standing::TooOld { from: sdk },
        Some(sdk) => Standing::Older { from: sdk },
    }
}

pub fn steps(from: Sdk, to: Sdk) -> impl Iterator<Item = &'static Migration> {
    MIGRATIONS
        .iter()
        .filter(move |migration| migration.to > from && migration.to <= to)
}

pub fn plan(root: &Path) -> Result<Plan> {
    plan_for(root, BUILD.sdk())
}

fn plan_for(root: &Path, here: Sdk) -> Result<Plan> {
    let from = match standing_of(project_sdk(root), here) {
        Standing::Older { from } => from,
        Standing::Current => bail!("This project already uses SDK {here}"),
        Standing::TooOld { from } => bail!(
            "SDK {from} is too old for a direct upgrade. Open this project in Asterune {OLDEST} first"
        ),
        Standing::Newer { needs } => {
            bail!("This project requires SDK {needs}. Install Asterune {needs} to open it")
        }
    };
    let rust = manifest(root)?["runtime"]["language"].as_str() == Some("rust");
    Ok(Plan {
        from,
        to: here,
        steps: steps(from, here)
            .map(|migration| migration.summary.to_owned())
            .collect(),
        rust,
        committed: crate::code::trust::trusted(root) && committed(root),
        backup: backup_path(root, from),
    })
}

pub fn upgrade(root: &Path, backup: bool) -> Result<Upgraded> {
    upgrade_to(root, backup, BUILD.sdk())
}

fn upgrade_to(root: &Path, backup: bool, here: Sdk) -> Result<Upgraded> {
    let plan = plan_for(root, here)?;
    let copy = if backup {
        copy_project(root, &plan.backup)?;
        Some(plan.backup.clone())
    } else {
        None
    };
    let mut changed = Vec::new();
    for migration in steps(plan.from, plan.to) {
        changed.extend(
            (migration.run)(root).with_context(|| format!("upgrading to SDK {}", migration.to))?,
        );
    }
    if plan.rust {
        changed.extend(bump_rust(root)?);
    }
    set_sdk(root, plan.to)?;
    changed.push(format!(
        "{MANIFEST_FILE}: runtime.sdk {} → {}",
        plan.from, plan.to
    ));
    Ok(Upgraded {
        backup: copy,
        changed,
    })
}

fn set_sdk(root: &Path, sdk: Sdk) -> Result<()> {
    let path = root.join(MANIFEST_FILE);
    let text = asterune_platform::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    let from = project_sdk(root).context("Project manifest has no runtime.sdk field")?;
    let moved = replace_sdk(&text, from, sdk).with_context(|| {
        format!(
            "Cannot update SDK {from} automatically in {}",
            path.display()
        )
    })?;
    asterune_platform::fs::write(&path, moved)
        .with_context(|| format!("writing {}", path.display()))
}

fn replace_sdk(text: &str, from: Sdk, to: Sdk) -> Option<String> {
    let mut found = None;
    let mut at = 0;
    while let Some(offset) = text[at..].find("\"sdk\"") {
        let key = at + offset;
        at = key + 5;
        let Some(value) = text[at..]
            .trim_start()
            .strip_prefix(':')
            .and_then(|rest| rest.trim_start().strip_prefix('"'))
        else {
            continue;
        };
        let Some(end) = value.find('"') else {
            continue;
        };
        if value[..end].parse::<Sdk>().ok() == Some(from) {
            if found.is_some() {
                return None;
            }
            let start = text.len() - value.len();
            found = Some((start, start + end));
        }
    }
    let (start, end) = found?;
    let moved = format!("{}{to}{}", &text[..start], &text[end..]);
    let mut expected: Value = serde_json::from_str(text).ok()?;
    *expected.get_mut("runtime")?.get_mut("sdk")? = Value::String(to.to_string());
    (serde_json::from_str::<Value>(&moved).ok()? == expected).then_some(moved)
}

fn bump_rust(root: &Path) -> Result<Vec<String>> {
    let requirement = asterune_build::native::asterune_requirement();
    let mut changed = Vec::new();
    for path in cargo_files(root) {
        let text = asterune_platform::fs::read_to_string(&path)?;
        let bumped = bump_cargo(&text, &requirement);
        if bumped != text {
            asterune_platform::fs::write(&path, &bumped)?;
            let shown = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            changed.push(format!("{shown}: asterune = \"{requirement}\""));
        }
    }
    Ok(changed)
}

fn cargo_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = asterune_platform::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !regenerable(&path) {
                    folders.push(path);
                }
            } else if name == "Cargo.toml" {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn regenerable(folder: &Path) -> bool {
    let Some(name) = folder.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let beside = |file: &str| {
        folder
            .parent()
            .is_some_and(|parent| asterune_platform::fs::is_file(parent.join(file)))
    };
    match name {
        ".git" => true,
        "target" => beside("Cargo.toml"),
        "node_modules" => beside("package.json"),
        "cook" => folder
            .parent()
            .is_some_and(|parent| parent.file_name().is_some_and(|name| name == ".asterune")),
        _ => false,
    }
}

pub fn bump_cargo(text: &str, requirement: &str) -> String {
    let Ok(mut document) = text.parse::<toml_edit::DocumentMut>() else {
        return text.to_owned();
    };
    const KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let mut tables: Vec<&mut toml_edit::Item> = Vec::new();
    let root = document.as_table_mut();
    let mut workspace = None;
    let mut targets = None;
    for (key, item) in root.iter_mut() {
        match key.get() {
            name if KINDS.contains(&name) => tables.push(item),
            "workspace" => workspace = Some(item),
            "target" => targets = Some(item),
            _ => {}
        }
    }
    if let Some(dependencies) = workspace
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|workspace| workspace.get_mut("dependencies"))
    {
        tables.push(dependencies);
    }
    if let Some(targets) = targets.and_then(toml_edit::Item::as_table_like_mut) {
        for (_, target) in targets.iter_mut() {
            if let Some(target) = target.as_table_like_mut() {
                for (key, item) in target.iter_mut() {
                    if KINDS.contains(&key.get()) {
                        tables.push(item);
                    }
                }
            }
        }
    }
    let mut changed = false;
    for table in tables {
        let Some(dependency) = table
            .as_table_like_mut()
            .and_then(|table| table.get_mut("asterune"))
        else {
            continue;
        };
        if let Some(value) = dependency.as_value_mut()
            && value.is_str()
        {
            let decor = value.decor().clone();
            *value = requirement.into();
            *value.decor_mut() = decor;
            changed = true;
        } else if let Some(fields) = dependency.as_table_like_mut()
            && !fields.contains_key("path")
            && !fields.contains_key("git")
            && let Some(version) = fields.get_mut("version").and_then(|v| v.as_value_mut())
        {
            let decor = version.decor().clone();
            *version = requirement.into();
            *version.decor_mut() = decor;
            changed = true;
        }
    }
    if changed {
        document.to_string()
    } else {
        text.to_owned()
    }
}

fn committed(root: &Path) -> bool {
    if !asterune_platform::fs::exists(root.join(".git")) {
        return false;
    }
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--untracked-files=normal"]);
    match asterune_spawn::output(&mut command) {
        Ok(output) => output.status.success() && output.stdout.iter().all(u8::is_ascii_whitespace),
        Err(_) => false,
    }
}

fn backup_path(root: &Path, from: Sdk) -> PathBuf {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_owned());
    let parent = root.parent().unwrap_or(root);
    let mut candidate = parent.join(format!("{name} (SDK {from} backup)"));
    let mut number = 2;
    while asterune_platform::fs::exists(&candidate) {
        candidate = parent.join(format!("{name} (SDK {from} backup {number})"));
        number += 1;
    }
    candidate
}

fn copy_project(from: &Path, to: &Path) -> Result<()> {
    asterune_platform::fs::create_dir_all(to)
        .with_context(|| format!("creating {}", to.display()))?;
    for entry in asterune_platform::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() && cfg!(unix) {
            let link = asterune_platform::fs::read_link(&source)
                .with_context(|| format!("reading the link {}", source.display()))?;
            asterune_update::files::write_link(&target, &link.to_string_lossy())
                .with_context(|| format!("copying the link {}", source.display()))?;
        } else if asterune_platform::fs::metadata(&source).is_ok_and(|meta| meta.is_dir()) {
            if !regenerable(&source) {
                copy_project(&source, &target)?;
            }
        } else {
            asterune_platform::fs::copy(&source, &target)
                .with_context(|| format!("copying {}", source.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sdk(text: &str) -> Sdk {
        text.parse().unwrap()
    }

    #[test]
    fn sdk_status_compares_project_and_installed_versions() {
        let here = sdk("26.3");
        assert_eq!(standing_of(Some(sdk("26.3")), here), Standing::Current);
        assert_eq!(standing_of(None, here), Standing::Current);
        assert_eq!(
            standing_of(Some(sdk("26.2")), here),
            Standing::Older { from: sdk("26.2") }
        );
        assert_eq!(
            standing_of(Some(sdk("27.1")), here),
            Standing::Newer { needs: sdk("27.1") }
        );
        assert_eq!(
            standing_of(Some(sdk("25.4")), here),
            Standing::TooOld { from: sdk("25.4") }
        );
    }

    #[cfg(unix)]
    #[test]
    fn untrusted_upgrade_plan_skips_git() {
        let folder = asterune_testkit::scratch("sdk-upgrade-untrusted-git");
        crate::session::pin_state_for_test(Some(folder.join("state")));
        let root = folder.join("Orbs");
        asterune_platform::fs::create_dir_all(&root).unwrap();
        asterune_platform::fs::write(
            root.join("asterune.json"),
            r#"{ "runtime": { "language": "astra", "sdk": "26.1" } }"#,
        )
        .unwrap();
        let made = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(made.success());
        let ran = folder.join("ran");
        let config = root.join(".git/config");
        let mut settings = asterune_platform::fs::read_to_string(&config).unwrap();
        settings.push_str(&format!(
            "[core]\n\tfsmonitor = \"touch '{}'; false\"\n",
            ran.display()
        ));
        asterune_platform::fs::write(&config, settings).unwrap();

        let plan = plan_for(&root, sdk("26.2")).unwrap();
        assert!(!plan.committed);
        assert!(!ran.exists());

        crate::code::trust::trust(&root).unwrap();
        plan_for(&root, sdk("26.2")).unwrap();
        assert!(ran.exists(), "git reads the settings of a trusted one");
        crate::session::pin_state_for_test(None);
    }

    #[test]
    fn sdk_upgrade_preserves_other_manifest_fields() {
        let text = "{\n\t\"name\": \"Orbs\",\n\t\"runtime\": { \"sdk\": \"26.1\", \"format\": 1 },\n\t\"about\": \"sdk\"\n}\n";
        assert_eq!(
            replace_sdk(text, sdk("26.1"), sdk("26.2")).as_deref(),
            Some(
                "{\n\t\"name\": \"Orbs\",\n\t\"runtime\": { \"sdk\": \"26.2\", \"format\": 1 },\n\t\"about\": \"sdk\"\n}\n"
            )
        );
        let nested = "{ \"extra\": { \"sdk\": \"26.1\" }, \"runtime\": { \"sdk\": \"26.1\" } }";
        assert_eq!(replace_sdk(nested, sdk("26.1"), sdk("26.2")), None);
    }

    #[test]
    fn dependency_upgrade_preserves_local_paths() {
        let text = "[dependencies]\nasterune = \"26.1\" # the SDK\nserde = \"1\"\n\n[dev-dependencies]\n  asterune = { version = \"26.1.0-beta.2\", features = [\"pathfinding\"] }\n\n[target.'cfg(unix)'.dependencies.asterune]\nversion = \"26.1\"\n\n[build-dependencies]\nasterune = { path = \"../asterune\" }\n";
        assert_eq!(
            bump_cargo(text, "26.2"),
            "[dependencies]\nasterune = \"26.2\" # the SDK\nserde = \"1\"\n\n[dev-dependencies]\n  asterune = { version = \"26.2\", features = [\"pathfinding\"] }\n\n[target.'cfg(unix)'.dependencies.asterune]\nversion = \"26.2\"\n\n[build-dependencies]\nasterune = { path = \"../asterune\" }\n"
        );
        assert_eq!(
            bump_cargo("asterune-extra = \"1\"\n", "26.2"),
            "asterune-extra = \"1\"\n"
        );
    }

    #[test]
    fn project_upgrade_creates_sibling_backup() {
        let folder = asterune_platform::fs::temp_dir().join(format!(
            "asterune-sdk-upgrade-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&folder);
        let root = folder.join("Orbs");
        asterune_platform::fs::create_dir_all(root.join("game/target")).unwrap();
        asterune_platform::fs::write(
            root.join(MANIFEST_FILE),
            "{\n  \"name\": \"Orbs\",\n  \"runtime\": { \"format\": 1, \"sdk\": \"25.4\", \"language\": \"rust\" }\n}\n",
        )
        .unwrap();
        asterune_platform::fs::write(
            root.join("game/Cargo.toml"),
            "[dependencies]\nasterune = \"25.4\"\n",
        )
        .unwrap();
        asterune_platform::fs::write(root.join("game/target/big"), "build output").unwrap();
        asterune_platform::fs::create_dir_all(root.join("assets/build")).unwrap();
        asterune_platform::fs::write(root.join("assets/build/tower.glb"), "mesh").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("build", root.join("assets/linked")).unwrap();
        let here = sdk("26.3");

        assert!(upgrade_to(&root, true, here).is_err());
        assert!(!backup_path(&root, sdk("25.4")).exists());

        set_sdk(&root, OLDEST).unwrap();
        let plan = plan_for(&root, here).unwrap();
        assert!(plan.rust && !plan.committed);
        let done = upgrade_to(&root, true, here).unwrap();
        let backup = done.backup.expect("asked for");
        assert_eq!(backup, plan.backup);
        assert!(backup.join("game/Cargo.toml").is_file());
        assert!(
            !backup.join("game/target").exists(),
            "build output is not copied"
        );
        assert!(backup.join("assets/build/tower.glb").is_file());
        #[cfg(unix)]
        assert_eq!(
            asterune_platform::fs::read_link(backup.join("assets/linked")).unwrap(),
            Path::new("build")
        );
        assert_eq!(project_sdk(&root), Some(here));
        assert_eq!(project_sdk(&backup), Some(OLDEST));
        let cargo = asterune_platform::fs::read_to_string(root.join("game/Cargo.toml")).unwrap();
        assert!(cargo.contains(&asterune_build::native::asterune_requirement()));
        assert!(plan_for(&root, here).is_err());
        let _ = asterune_platform::fs::remove_dir_all(&folder);
    }

    #[test]
    fn migration_removes_legacy_water_properties() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-sdk-upgrade-water-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        };
        let read = |file: &str| asterune_platform::fs::read_to_string(root.join(file)).unwrap();
        write(MANIFEST_FILE, "{ \"runtime\": { \"sdk\": \"26.1\" } }\n");
        write(
            "scenes/main/Terrain.json",
            "{\n\t\"class\": \"Terrain\",\n\t\"id\": \"b6vtftxdaq67t\",\n\t\"properties\": {\n\t\t\"WaterColor\": [0.05, 0.33, 0.36],\n\t\t\"WaterWaveSpeed\": 2.8\n\t}\n}\n",
        );
        let lake =
            "{\n\t\"class\": \"Folder\",\n\t\"properties\": {\n\t\t\"WaterColor\": 1\n\t}\n}\n";
        write("scenes/main/Lake.json", lake);
        write(
            "Shared/Terrain.json",
            "{ \"class\": \"Terrain\", \"properties\": { \"WaterColor\": 1 } }",
        );

        let done = upgrade_to(&root, false, sdk("26.2")).unwrap();
        assert_eq!(
            read("scenes/main/Terrain.json"),
            "{\n\t\"class\": \"Terrain\",\n\t\"id\": \"b6vtftxdaq67t\"\n}\n"
        );
        assert_eq!(read("scenes/main/Lake.json"), lake);
        assert!(read("Shared/Terrain.json").contains("WaterColor"));
        assert_eq!(done.changed.len(), 2, "{:?}", done.changed);
        assert!(done.changed[0].starts_with("scenes/main/Terrain.json: 2 "));
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn migration_preserves_linear_hex_appearance() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-sdk-upgrade-hex-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        };
        write(MANIFEST_FILE, "{ \"runtime\": { \"sdk\": \"26.1\" } }\n");
        let scene = |lid: &str| {
            format!(
                "{{ \"class\": \"Object\", \"components\": {{ \"@PointLight\": {{ \"Color\": \"#808080\" }}, \"@Renderable\": {{ \"Color\": [0.5, 0.5, 0.5] }} }}, \"children\": [ {{ \"class\": \"Object\", \"components\": {{ \"@Renderable\": {{ \"Color\": \"{lid}\" }} }} }} ] }}"
            )
        };
        write("scenes/main/Crate.json", &scene("#8000ff"));
        write("Shared/White.json", &scene("#ffffff"));

        let done = upgrade_to(&root, false, sdk("26.2")).unwrap();
        let read = |file: &str| {
            parse(&asterune_platform::fs::read_to_string(root.join(file)).unwrap()).unwrap()
        };
        assert_eq!(
            read("scenes/main/Crate.json").to_compact(),
            parse(&scene("#bc00ff")).unwrap().to_compact()
        );
        assert_eq!(done.changed.len(), 2, "{:?}", done.changed);
        assert!(done.changed[0].starts_with("scenes/main/Crate.json: 1 "));
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}
