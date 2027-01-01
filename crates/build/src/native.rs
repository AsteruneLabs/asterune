use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Deserialize;

use crate::runtime::{Language, Runtime};

pub mod android;
pub mod astra_modules;
mod build_time;
mod cargo;
pub mod desktop;
pub mod packages;
#[cfg(not(target_family = "wasm"))]
mod sdk_archive;

pub use cargo::{BuildEvent, CargoStatus, below_interface};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    Client,
    Server,
    Offline,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Client, Role::Server, Role::Offline];

    pub const fn id(self) -> &'static str {
        match self {
            Role::Client => "client",
            Role::Server => "server",
            Role::Offline => "offline",
        }
    }

    pub const fn target(self) -> crate::Target {
        match self {
            Role::Client => crate::Target::Client,
            Role::Server => crate::Target::Server,
            Role::Offline => crate::Target::Offline,
        }
    }

    pub fn parse(id: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.id() == id)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Dev,
    Shipping,
}

impl Profile {
    pub const fn cargo(self) -> &'static str {
        match self {
            Profile::Dev => "dev",
            Profile::Shipping => GAME_SHIPPING,
        }
    }

    pub const fn directory(self) -> &'static str {
        match self {
            Profile::Dev => "debug",
            Profile::Shipping => GAME_SHIPPING,
        }
    }
}

const TEXTURE_ENCODER: &str = "texture-encoder";

fn dev_features(command: &mut Command, profile: Profile, role: Role) {
    if profile == Profile::Dev && role != Role::Server {
        command.arg("--features").arg(TEXTURE_ENCODER);
    }
}

const GAME_SHIPPING: &str = "game-shipping";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sdk {
    root: PathBuf,
}

impl Sdk {
    pub fn locate() -> Result<Sdk, BuildError> {
        if let Some(root) = asterune_env::SDK.os() {
            return Sdk::at(Path::new(&root));
        }
        #[cfg(not(target_family = "wasm"))]
        if let Some(root) = sdk_archive::unpacked()? {
            return Sdk::at(&root);
        }
        Sdk::at(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
    }

    pub fn at(root: &Path) -> Result<Sdk, BuildError> {
        let root = root
            .canonicalize()
            .map(asterune_fs::path::simplified)
            .map_err(|error| BuildError::Sdk(format!("{}: {error}", root.display())))?;
        if !asterune_platform::fs::is_file(root.join("crates/asterune/Cargo.toml"))
            || !asterune_platform::fs::is_file(root.join("Cargo.lock"))
        {
            return Err(BuildError::Sdk(format!(
                "{} is not an Asterune SDK (no crates/asterune or Cargo.lock); set ASTERUNE_SDK",
                root.display()
            )));
        }
        Ok(Sdk { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn target_dir(&self) -> PathBuf {
        asterune_env::TARGET_DIR
            .os()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.root.join("target"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    Sdk(String),
    Project(String),
    Io(String),
    Cargo(String),
    Failed {
        role: Role,
        diagnostics: Vec<Diagnostic>,
    },
    Cancelled,
    ModuleFailed {
        module: String,
        diagnostics: Vec<Diagnostic>,
    },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sdk(message)
            | Self::Project(message)
            | Self::Io(message)
            | Self::Cargo(message) => f.write_str(message),
            Self::Cancelled => f.write_str("the build was cancelled"),
            Self::ModuleFailed {
                module,
                diagnostics,
            } => match diagnostics.iter().find(|d| d.level == Level::Error) {
                Some(first) => write!(
                    f,
                    "native module '{module}' failed to build; the first error: {}",
                    first.headline()
                ),
                None => write!(
                    f,
                    "native module '{module}' failed to build; Cargo said why above"
                ),
            },
            Self::Failed { role, diagnostics } => {
                let errors = diagnostics
                    .iter()
                    .filter(|d| d.level == Level::Error)
                    .count();
                match diagnostics.iter().find(|d| d.level == Level::Error) {
                    Some(first) => write!(
                        f,
                        "the {role} build failed with {errors} error(s); the first: {}",
                        first.headline()
                    ),
                    None => write!(f, "the {role} build failed; Cargo said why above"),
                }
            }
        }
    }
}

impl std::error::Error for BuildError {}

fn io(path: &Path) -> impl Fn(std::io::Error) -> BuildError + '_ {
    move |error| BuildError::Io(format!("{}: {error}", path.display()))
}

#[derive(Clone, Debug)]
pub struct NativeProject {
    root: PathBuf,
    runtime: Runtime,
    package: String,
    package_dir: PathBuf,
}

impl NativeProject {
    pub fn open(root: &Path) -> Result<NativeProject, BuildError> {
        let path = root.join(crate::MANIFEST_FILE);
        let text = asterune_platform::fs::read_to_string(&path).map_err(io(&path))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| BuildError::Project(format!("{}: {error}", path.display())))?;
        let runtime = value.get("runtime").ok_or_else(|| {
            BuildError::Project(format!(
                "{} {}",
                path.display(),
                crate::runtime::missing_message()
            ))
        })?;
        let runtime: Runtime = serde_json::from_value(runtime.clone()).map_err(|error| {
            BuildError::Project(format!("{}: runtime: {error}", path.display()))
        })?;
        NativeProject::new(root, runtime)
    }

    pub fn new(root: &Path, runtime: Runtime) -> Result<NativeProject, BuildError> {
        let root = asterune_fs::canonicalize(root).map_err(io(root))?;
        let problems = runtime.problems();
        if !problems.is_empty() {
            let problems: Vec<String> = problems.iter().map(ToString::to_string).collect();
            return Err(BuildError::Project(format!(
                "asterune.json cannot be built: {}",
                problems.join("; ")
            )));
        }
        if runtime.language != Language::Rust {
            return Err(BuildError::Project(
                "this is an Astra game (runtime.language is \"astra\"): it plays on a prebuilt template and has nothing to build"
                    .into(),
            ));
        }
        let package = runtime
            .gameplay
            .clone()
            .expect("a Rust composition names its gameplay package");
        let package_dir = root.join(&package);
        if !asterune_platform::fs::is_file(package_dir.join("Cargo.toml")) {
            return Err(BuildError::Project(format!(
                "runtime.gameplay is {package:?}, but there is no {}",
                package_dir.join("Cargo.toml").display()
            )));
        }
        Ok(NativeProject {
            root: root.to_path_buf(),
            runtime,
            package,
            package_dir,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub fn package_dir(&self) -> &Path {
        &self.package_dir
    }

    pub fn package(&self) -> &str {
        &self.package
    }

    pub fn executable_name(&self, role: Role) -> String {
        format!("{}{}", self.root_crate(role), std::env::consts::EXE_SUFFIX)
    }

    pub fn packages(&self) -> Vec<PathBuf> {
        let mut packages = vec![self.package_dir.clone()];
        for part in ["shared", "client", "server"] {
            let split = self.root.join(format!("{}-{part}", self.package));
            if asterune_platform::fs::is_file(split.join("Cargo.toml")) {
                packages.push(split);
            }
        }
        packages
    }

    pub fn root_dir(&self, role: Role) -> PathBuf {
        self.root.join(".asterune").join("build").join(role.id())
    }

    pub fn root_crate(&self, role: Role) -> String {
        use sha2::{Digest, Sha256};
        let root = asterune_fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let digest = Sha256::digest(root.to_string_lossy().as_bytes());
        let short: String = digest
            .iter()
            .take(4)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{}-{role}-{short}", self.package)
    }
}

fn sdk_sections(sdk: &Sdk) -> Result<String, BuildError> {
    let path = sdk.root.join("Cargo.toml");
    let text = asterune_platform::fs::read_to_string(&path).map_err(io(&path))?;
    let mut out = String::new();
    let mut keep = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            keep = trimmed.starts_with("[patch.") || trimmed.starts_with("[profile.");
            if keep {
                out.push('\n');
            }
        }
        if keep && !trimmed.starts_with('#') {
            out.push_str(&absolute_value(line, "path = \"", &sdk.root));
            out.push('\n');
        }
    }
    Ok(game_dev_profiles(&out))
}

fn game_dev_profiles(sections: &str) -> String {
    const WILDCARD: &str = "[profile.dev.package.\"*\"]";
    const OPTIMISED: &str = "opt-level = 2";
    let mut tables: Vec<Vec<&str>> = vec![Vec::new()];
    for line in sections.lines() {
        if line.trim_start().starts_with('[') {
            tables.push(Vec::new());
        }
        tables.last_mut().expect("a table").push(line);
    }
    let mut out = String::new();
    for table in tables {
        let header = table.first().map_or("", |line| line.trim());
        let wildcard = header == WILDCARD;
        let settings = table.iter().skip(1).map(|line| line.trim());
        if !wildcard
            && header.starts_with("[profile.dev.package.")
            && settings.filter(|line| !line.is_empty()).eq([OPTIMISED])
        {
            continue;
        }
        for line in table {
            let level = wildcard && line.trim_start().starts_with("opt-level");
            out.push_str(if level { OPTIMISED } else { line });
            out.push('\n');
        }
    }
    out
}

fn gameplay_profiles(project: &NativeProject) -> String {
    let shipping = format!(
        "\n# A game's export: the SDK's shipping profile, with ThinLTO in 16\n\
         # units (fat LTO in one would take minutes on every export).\n\
         [profile.{GAME_SHIPPING}]\n\
         inherits = \"shipping\"\n\
         lto = \"thin\"\n\
         codegen-units = 16\n"
    );
    let games: String = project
        .packages()
        .iter()
        .filter_map(|dir| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .map(|package| {
            format!(
                "\n# The game's own code: fast to rebuild, debuggable.\n\
                 [profile.dev.package.{package:?}]\n\
                 opt-level = 0\n\
                 debug = \"full\"\n"
            )
        })
        .collect();
    shipping + &games
}

fn toml_string(path: &Path) -> String {
    let mut out = String::from("\"");
    for c in path.display().to_string().chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn absolute_value(line: &str, key: &str, base: &Path) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(key) {
        let start = at + key.len();
        let Some(end) = rest[start..].find('"') else {
            break;
        };
        out.push_str(&rest[..start - 1]);
        out.push_str(&toml_string(&base.join(&rest[start..start + end])));
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn asterune_requirement() -> String {
    let build = asterune_version::BUILD;
    match build.channel {
        asterune_version::Channel::Stable => build.sdk().to_string(),
        _ => build.version.to_string(),
    }
}

const CONFIG_MARK: &str = "# Generated by Asterune";

fn with_asterune_patch(sections: &str, sdk: &Sdk) -> String {
    let line = format!(
        "asterune = {{ path = {} }}\n",
        toml_string(&sdk.root.join("crates/asterune"))
    );
    match sections.find("[patch.crates-io]\n") {
        Some(at) => {
            let insert = at + "[patch.crates-io]\n".len();
            format!("{}{line}{}", &sections[..insert], &sections[insert..])
        }
        None => format!("{sections}\n[patch.crates-io]\n{line}"),
    }
}

fn sdk_config(sdk: &Sdk) -> String {
    let Ok(text) = asterune_platform::fs::read_to_string(sdk.root.join(".cargo/config.toml"))
    else {
        return String::new();
    };
    let mut out = String::new();
    let mut keep = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            keep = trimmed.starts_with("[target.") || trimmed == "[env]";
            if keep {
                out.push('\n');
            }
        }
        if !keep || trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if line.contains("value = \"") && line.contains("relative = true") {
            let fixed = absolute_value(line, "value = \"", &sdk.root)
                .replace(", relative = true", "")
                .replace("relative = true, ", "");
            out.push_str(&fixed);
            out.push('\n');
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub fn prepare(project: &NativeProject, sdk: &Sdk) -> Result<(), BuildError> {
    let workspace = project.root.join("Cargo.toml");
    if !asterune_platform::fs::is_file(&workspace) {
        return Err(BuildError::Project(format!(
            "{} is missing: a Rust game's folder is a Cargo workspace of its packages (`asterune new` writes it)",
            workspace.display()
        )));
    }
    let lock = project.root.join("Cargo.lock");
    if !asterune_platform::fs::exists(&lock) {
        asterune_platform::fs::copy(sdk.root.join("Cargo.lock"), &lock).map_err(io(&lock))?;
        asterune_platform::fs::OpenOptions::new()
            .append(true)
            .open(&lock)
            .and_then(|file| file.set_modified(asterune_platform::time::UNIX_EPOCH))
            .map_err(io(&lock))?;
    }
    let config = project.root.join(".cargo/config.toml");
    let ours = asterune_platform::fs::read_to_string(&config)
        .map(|text| text.starts_with(CONFIG_MARK))
        .unwrap_or(true);
    if ours {
        let text = format!(
            "{CONFIG_MARK} for this machine's SDK ({sdk}), so Cargo, rust-analyzer and\n\
             # any editor build the game as `asterune build` does. Written again by\n\
             # each build: keep it out of version control. To keep a config of your\n\
             # own, remove the first line (Asterune then leaves it alone) and keep\n\
             # its `asterune` patch pointing at your SDK.\n\
             \n\
             [build]\n\
             # The SDK's build cache, which Studio's builds share.\n\
             target-dir = {target}\n\
             {flags}{sections}{gameplay}",
            sdk = sdk.root.display(),
            target = toml_string(&sdk.target_dir()),
            flags = if project.root.starts_with(&sdk.root) {
                String::new()
            } else {
                sdk_config(sdk)
            },
            sections = with_asterune_patch(&sdk_sections(sdk)?, sdk),
            gameplay = gameplay_profiles(project),
        );
        asterune_platform::fs::create_dir_all(config.parent().expect("a folder"))
            .map_err(io(&config))?;
        write_if_changed(&config, &text)?;
    }
    Ok(())
}

fn seed_lock(project: &str, sdk: &str) -> String {
    fn blocks(text: &str) -> (&str, Vec<&str>) {
        let mut parts = text.split("\n[[package]]\n");
        let head = parts.next().unwrap_or_default();
        (head, parts.collect())
    }
    fn key(block: &str) -> Vec<&str> {
        block
            .lines()
            .filter(|line| {
                line.starts_with("name = ")
                    || line.starts_with("version = ")
                    || line.starts_with("source = ")
            })
            .collect()
    }
    let (head, mut ours) = blocks(project);
    let known: std::collections::HashSet<Vec<&str>> = ours.iter().map(|block| key(block)).collect();
    let (_, theirs) = blocks(sdk);
    ours.extend(
        theirs
            .into_iter()
            .filter(|block| !known.contains(&key(block))),
    );
    let mut out = head.to_owned();
    for block in ours {
        out.push_str("\n[[package]]\n");
        out.push_str(block.trim_end_matches('\n'));
        out.push('\n');
    }
    out
}

fn refresh_lock(project: &NativeProject, locked: bool) -> Result<(), BuildError> {
    let lock = project.root.join("Cargo.lock");
    let modified = |path: &Path| {
        asterune_platform::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    };
    let lock_time = modified(&lock);
    let mut manifests = vec![project.root.join("Cargo.toml")];
    manifests.extend(
        project
            .packages()
            .into_iter()
            .map(|dir| dir.join("Cargo.toml")),
    );
    let stale = lock_time.is_none()
        || manifests
            .iter()
            .any(|manifest| modified(manifest).is_some_and(|time| Some(time) > lock_time));
    if !stale && !locked {
        return Ok(());
    }
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .args(["metadata", "--format-version", "1", "--color=never"])
        .arg("--manifest-path")
        .arg(project.root.join("Cargo.toml"))
        .current_dir(&project.root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .map_err(|error| BuildError::Cargo(format!("cannot start cargo: {error}")))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said
            .lines()
            .skip_while(|line| !line.starts_with("error"))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(BuildError::Cargo(format!(
            "Cargo could not read the project: {}",
            said.trim().trim_start_matches("error:").trim()
        )));
    }
    if !stale {
        return Ok(());
    }
    let file = asterune_platform::fs::OpenOptions::new()
        .append(true)
        .open(&lock)
        .map_err(io(&lock))?;
    file.set_modified(asterune_platform::time::SystemTime::now())
        .map_err(io(&lock))
}

pub fn set_up(project: &NativeProject, sdk: &Sdk) -> Result<(), BuildError> {
    prepare(project, sdk)?;
    write_root(project, sdk, Role::Offline)?;
    editor_settings(project)
}

pub fn editor_settings(project: &NativeProject) -> Result<(), BuildError> {
    let linked = serde_json::json!([".asterune/build/offline/Cargo.toml"]);
    merge_settings(
        &project.root.join(".vscode/settings.json"),
        &serde_json::json!({
            "rust-analyzer.linkedProjects": linked,
            "rust-analyzer.cargo.targetDir": true,
        }),
    )?;
    merge_settings(
        &project.root.join(".zed/settings.json"),
        &serde_json::json!({
            "lsp": { "rust-analyzer": { "initialization_options": {
                "linkedProjects": linked,
                "cargo": { "targetDir": true },
            } } }
        }),
    )
}

fn merge_settings(path: &Path, wanted: &serde_json::Value) -> Result<(), BuildError> {
    fn add_missing(into: &mut serde_json::Value, wanted: &serde_json::Value) -> bool {
        let (Some(into), Some(wanted)) = (into.as_object_mut(), wanted.as_object()) else {
            return false;
        };
        let mut changed = false;
        for (key, value) in wanted {
            match into.get_mut(key) {
                Some(have) if have.is_object() && value.is_object() => {
                    changed |= add_missing(have, value);
                }
                Some(_) => {}
                None => {
                    into.insert(key.clone(), value.clone());
                    changed = true;
                }
            }
        }
        changed
    }
    let mut settings = match asterune_platform::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) if value.is_object() => value,
            _ => return Ok(()),
        },
        Err(_) => serde_json::json!({}),
    };
    if add_missing(&mut settings, wanted) {
        asterune_platform::fs::create_dir_all(path.parent().expect("a folder"))
            .map_err(io(path))?;
        let text = serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n";
        write_if_changed(path, &text)?;
    }
    Ok(())
}

pub fn write_root(project: &NativeProject, sdk: &Sdk, role: Role) -> Result<PathBuf, BuildError> {
    let dir = project.root_dir(role);
    let src = dir.join("src");
    asterune_platform::fs::create_dir_all(&src).map_err(io(&src))?;
    let name = project.root_crate(role);
    let crates = packages::package_crates(project, sdk)?;
    packages::sync_gameplay_dependencies(project, &crates)?;
    let manifest = format!(
        "# Generated by `asterune build` for the {role} role. Do not edit: it is\n\
         # written again on every build.\n\
         [package]\n\
         name = {name:?}\n\
         version = \"0.0.0\"\n\
         edition = \"2024\"\n\
         publish = false\n\
         \n\
         [[bin]]\n\
         name = {name:?}\n\
         path = \"src/main.rs\"\n\
         \n\
         [features]\n\
         {TEXTURE_ENCODER} = [\"asterune/{TEXTURE_ENCODER}\"]\n\
         \n\
         [dependencies]\n\
         game = {{ package = {package:?}, path = {game}, default-features = false, features = [{role:?}] }}\n\
         asterune = {{ path = {asterune}, features = [{role:?}{features}] }}\n\
         {package_crates}\
         \n\
         # Its own workspace: the game's roles never build together.\n\
         [workspace]\n\
         {sections}{gameplay}",
        package = project.package,
        features = crate::templates::features(&project.runtime.modules_for(Some(role.target())))
            .into_iter()
            .map(|feature| format!(", {feature:?}"))
            .collect::<String>(),
        game = toml_string(&project.package_dir),
        asterune = toml_string(&sdk.root.join("crates/asterune")),
        role = role.id(),
        sections = with_asterune_patch(&sdk_sections(sdk)?, sdk),
        gameplay = gameplay_profiles(project),
        package_crates = packages::root_dependencies(&crates, role.id()),
    );
    prepare(project, sdk)?;
    let code = code_id(project, role)?;
    let main = format!(
        "// Generated by `asterune build` for the {role} role. Do not edit.\n\
         \n\
         /// Which build of the game this is: an exported volume made with\n\
         /// another refuses to play with it.\n\
         const CODE_ID: &str = {code:?};\n\
         \n\
         {install}\n\
         fn main() -> asterune::Result {{\n    asterune::run_build(install, CODE_ID)\n}}\n",
        install = packages::install_function(&crates),
    );
    write_if_changed(&src.join("main.rs"), &main)?;
    if let Ok(receipt) = project.runtime.receipt(Some(role.target())) {
        let text = serde_json::to_string_pretty(&receipt).unwrap_or_default() + "\n";
        write_if_changed(&dir.join("receipt.json"), &text)?;
    }
    let lock = dir.join("Cargo.lock");
    let shared = project.root.join("Cargo.lock");
    if let Ok(text) = asterune_platform::fs::read_to_string(&shared) {
        let sdk_lock =
            asterune_platform::fs::read_to_string(sdk.root.join("Cargo.lock")).unwrap_or_default();
        write_if_changed(&lock, &seed_lock(&text, &sdk_lock))?;
    }
    let path = dir.join("Cargo.toml");
    if !asterune_platform::fs::exists(&path) {
        write_if_changed(&path, &manifest)?;
    }
    let package_manifests: Vec<PathBuf> = project
        .packages()
        .into_iter()
        .map(|dir| dir.join("Cargo.toml"))
        .collect();
    let build_time = build_time::section(
        &dir,
        &sdk.root,
        &project.root,
        &name,
        &package_manifests,
        &manifest,
    );
    write_if_changed(&path, &format!("{manifest}{build_time}"))?;
    Ok(dir)
}

pub fn audit_canaries<'a>(
    artifact: &Path,
    canaries: &[&'a str],
) -> Result<Vec<&'a str>, BuildError> {
    let bytes = asterune_platform::fs::read(artifact).map_err(io(artifact))?;
    Ok(canaries
        .iter()
        .copied()
        .filter(|canary| {
            let needle = canary.as_bytes();
            !needle.is_empty() && bytes.windows(needle.len()).any(|window| window == needle)
        })
        .collect())
}

pub fn build_inputs(project: &NativeProject, sdk: &Sdk) -> Vec<PathBuf> {
    inputs_in(project, &sdk.root, &sdk.target_dir())
}

fn inputs_in(project: &NativeProject, sdk_root: &Path, target: &Path) -> Vec<PathBuf> {
    let mut files = source_files(project);
    files.extend(read_by(project, sdk_root, target, &Role::ALL));
    files.into_iter().collect()
}

fn role_inputs(
    project: &NativeProject,
    sdk_root: &Path,
    target: &Path,
    role: Role,
) -> Vec<PathBuf> {
    let read = read_by(project, sdk_root, target, &[role]);
    if read.is_empty() {
        return inputs_in(project, sdk_root, target);
    }
    let mut files: std::collections::BTreeSet<PathBuf> = source_files(project)
        .into_iter()
        .filter(|path| path.extension().is_none_or(|extension| extension != "rs"))
        .collect();
    files.extend(read);
    files.into_iter().collect()
}

pub fn source_files(project: &NativeProject) -> std::collections::BTreeSet<PathBuf> {
    let mut files = std::collections::BTreeSet::new();
    let mut stack = vec![project.root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = asterune_platform::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if asterune_platform::fs::is_dir(&path) {
                if !skipped_directory(&name) {
                    stack.push(path);
                }
            } else if name.ends_with(".rs") || name == "Cargo.toml" || name == "Cargo.lock" {
                files.insert(path);
            }
        }
    }
    files
}

fn read_by(
    project: &NativeProject,
    sdk_root: &Path,
    target: &Path,
    roles: &[Role],
) -> std::collections::BTreeSet<PathBuf> {
    let mut files = std::collections::BTreeSet::new();
    let generated = project.root.join(".asterune");
    for &role in roles {
        let stem = project.root_crate(role);
        for profile in [Profile::Dev, Profile::Shipping] {
            let info = target.join(profile.directory()).join(format!("{stem}.d"));
            let Ok(text) = asterune_platform::fs::read_to_string(&info) else {
                continue;
            };
            for path in dep_info(&text) {
                let ours = path.starts_with(&project.root);
                let elsewhere = !path.starts_with(sdk_root)
                    && !path.starts_with(target)
                    && !path.components().any(|part| {
                        matches!(part.as_os_str().to_str(), Some(".cargo" | ".rustup"))
                    });
                if !asterune_platform::fs::exists(&path) {
                    continue;
                }
                if (ours && !path.starts_with(&generated)) || (!ours && elsewhere) {
                    if asterune_platform::fs::is_dir(&path) {
                        let mut dirs = vec![path];
                        while let Some(dir) = dirs.pop() {
                            for entry in asterune_platform::fs::read_dir(&dir)
                                .into_iter()
                                .flatten()
                                .flatten()
                            {
                                let path = entry.path();
                                if !asterune_platform::fs::is_dir(&path) {
                                    files.insert(path);
                                } else if !skipped_directory(&entry.file_name().to_string_lossy()) {
                                    dirs.push(path);
                                }
                            }
                        }
                    } else {
                        files.insert(path);
                    }
                }
            }
        }
    }
    files
}

fn skipped_directory(name: &str) -> bool {
    matches!(
        name,
        "target" | ".asterune" | ".git" | "node_modules" | ".cargo"
    )
}

fn dep_info(text: &str) -> Vec<PathBuf> {
    let joined = text.replace("\\\n", " ");
    let Some((_, inputs)) = joined.split_once(": ") else {
        return Vec::new();
    };
    let inputs = inputs.lines().next().unwrap_or_default();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = inputs.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&' ') => {
                current.push(' ');
                chars.next();
            }
            ' ' => {
                if !current.is_empty() {
                    out.push(PathBuf::from(std::mem::take(&mut current)));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(PathBuf::from(current));
    }
    out
}

pub fn inputs_fingerprint(inputs: &[PathBuf]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for path in inputs {
        path.hash(&mut hasher);
        if let Ok(metadata) = asterune_platform::fs::metadata(path) {
            metadata.len().hash(&mut hasher);
            metadata.modified().ok().hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub fn code_id(project: &NativeProject, role: Role) -> Result<String, BuildError> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let receipt = project
        .runtime
        .receipt(None)
        .map(|receipt| receipt.digest)
        .unwrap_or_default();
    hasher.update(receipt.as_bytes());
    let files = match Sdk::locate() {
        Ok(sdk) => role_inputs(project, &sdk.root, &sdk.target_dir(), role),
        Err(_) => Vec::new(),
    };
    for file in files {
        let relative = file.strip_prefix(&project.root).unwrap_or(&file);
        hasher.update(relative.to_string_lossy().replace('\\', "/").as_bytes());
        hasher.update([0]);
        hasher.update(asterune_platform::fs::read(&file).map_err(io(&file))?);
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    let mut out = String::from("sha256:");
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn write_if_changed(path: &Path, text: &str) -> Result<(), BuildError> {
    if asterune_platform::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    asterune_platform::fs::write(path, text).map_err(io(path))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
    Note,
    Help,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    pub code: Option<String>,
    pub location: Option<(PathBuf, u32, u32)>,
    pub end: Option<(u32, u32)>,
    pub rendered: String,
}

impl Diagnostic {
    pub fn headline(&self) -> String {
        match &self.location {
            Some((file, line, column)) => {
                format!("{}:{line}:{column}: {}", file.display(), self.message)
            }
            None => self.message.clone(),
        }
    }
}

#[derive(Deserialize)]
struct CargoLine {
    reason: String,
    #[serde(default)]
    message: Option<RustcMessage>,
    #[serde(default)]
    executable: Option<PathBuf>,
    #[serde(default)]
    filenames: Vec<PathBuf>,
    #[serde(default)]
    target: Option<CargoTarget>,
    #[serde(default)]
    success: Option<bool>,
}

#[derive(Deserialize)]
struct CargoTarget {
    name: String,
    kind: Vec<String>,
}

#[derive(Deserialize)]
struct RustcMessage {
    level: Level,
    message: String,
    #[serde(default)]
    code: Option<RustcCode>,
    #[serde(default)]
    spans: Vec<RustcSpan>,
    #[serde(default)]
    rendered: Option<String>,
}

#[derive(Deserialize)]
struct RustcCode {
    code: String,
}

#[derive(Deserialize)]
struct RustcSpan {
    file_name: PathBuf,
    line_start: u32,
    column_start: u32,
    #[serde(default)]
    line_end: u32,
    #[serde(default)]
    column_end: u32,
    is_primary: bool,
}

type CargoMessage = RustcMessage;

impl RustcMessage {
    fn into_diagnostic(self) -> Diagnostic {
        let primary = self.spans.iter().find(|span| span.is_primary);
        Diagnostic {
            level: self.level,
            location: primary
                .map(|span| (span.file_name.clone(), span.line_start, span.column_start)),
            end: primary
                .filter(|span| span.line_end > 0)
                .map(|span| (span.line_end, span.column_end)),
            message: self.message,
            code: self.code.map(|code| code.code),
            rendered: self.rendered.unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Built {
    pub role: Role,
    pub executable: PathBuf,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug)]
pub struct BuildOptions {
    pub profile: Profile,
    pub locked: bool,
    pub status: CargoStatus,
    pub cancel: Option<Arc<AtomicBool>>,
    pub background: bool,
    pub target: Option<desktop::Desktop>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            profile: Profile::Dev,
            locked: false,
            status: CargoStatus::Terminal,
            cancel: None,
            background: false,
            target: None,
        }
    }
}

pub fn build(
    project: &NativeProject,
    sdk: &Sdk,
    role: Role,
    options: &BuildOptions,
    mut progress: impl FnMut(BuildEvent<'_>),
) -> Result<Built, BuildError> {
    prepare(project, sdk)?;
    refresh_lock(project, options.locked)?;
    let cross = match (options.target, desktop::Desktop::host()) {
        (Some(target), Some(host)) => desktop::toolchain(target, host, &desktop::Found::here())?,
        (Some(target), None) => {
            return Err(BuildError::Sdk(format!(
                "this machine cannot build for {}",
                target.label()
            )));
        }
        (None, _) => None,
    };
    let mut built = build_pass(project, sdk, role, options, cross.as_ref(), &mut progress)?;
    for _ in 0..2 {
        if embedded_code_id(project, role).as_deref() == Some(code_id(project, role)?.as_str()) {
            break;
        }
        built = build_pass(project, sdk, role, options, cross.as_ref(), &mut |event| {
            if !matches!(event, BuildEvent::Diagnostic(_)) {
                progress(event);
            }
        })?;
    }
    Ok(built)
}

pub fn embedded_code_id(project: &NativeProject, role: Role) -> Option<String> {
    let main =
        asterune_platform::fs::read_to_string(project.root_dir(role).join("src/main.rs")).ok()?;
    let (_, rest) = main.split_once("const CODE_ID: &str = \"")?;
    let (code, _) = rest.split_once('"')?;
    Some(code.to_owned())
}

fn build_pass(
    project: &NativeProject,
    sdk: &Sdk,
    role: Role,
    options: &BuildOptions,
    cross: Option<&desktop::Toolchain>,
    progress: &mut dyn FnMut(BuildEvent<'_>),
) -> Result<Built, BuildError> {
    let root = write_root(project, sdk, role)?;
    let name = project.root_crate(role);
    let mut command = match cross {
        Some(cross) => {
            let mut command = Command::new(&cross.program);
            command
                .args(&cross.subcommand)
                .arg("--target")
                .arg(cross.triple);
            command.envs(cross.env.iter().map(|(name, value)| (name, value)));
            command
        }
        None => {
            let mut command =
                Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
            command.arg("build");
            command
        }
    };
    command
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("--profile")
        .arg(options.profile.cargo())
        .arg("--message-format=json-diagnostic-rendered-ansi")
        .env("CARGO_TARGET_DIR", sdk.target_dir())
        .current_dir(&sdk.root)
        .stderr(Stdio::inherit());
    dev_features(&mut command, options.profile, role);
    let mut diagnostics = Vec::new();
    let mut executable = None;
    let mut finished = None;
    let status = cargo::drive(command, "cargo", options, |said| match said {
        cargo::Said::Event(event) => progress(event),
        cargo::Said::Json(line) => {
            let Ok(parsed) = serde_json::from_str::<CargoLine>(line) else {
                return;
            };
            match parsed.reason.as_str() {
                "compiler-message" => {
                    if let Some(diagnostic) = parsed.message.map(CargoMessage::into_diagnostic) {
                        progress(BuildEvent::Diagnostic(&diagnostic));
                        diagnostics.push(diagnostic);
                    }
                }
                "compiler-artifact" => {
                    if let (Some(path), Some(target)) = (parsed.executable, parsed.target)
                        && target.name == name
                        && target.kind.iter().any(|kind| kind == "bin")
                    {
                        executable = Some(path);
                    }
                }
                "build-finished" => finished = parsed.success,
                _ => {}
            }
        }
    })?;
    match (status.success() && finished != Some(false), executable) {
        (true, Some(executable)) => Ok(Built {
            role,
            executable,
            diagnostics,
        }),
        (true, None) => {
            let mut dir = sdk.target_dir();
            if let Some(cross) = cross {
                dir = dir.join(cross.triple);
            }
            let suffix = options
                .target
                .map_or(std::env::consts::EXE_SUFFIX, desktop::Desktop::exe_suffix);
            let executable = dir
                .join(options.profile.directory())
                .join(format!("{}{suffix}", project.root_crate(role)));
            if asterune_platform::fs::is_file(&executable) {
                Ok(Built {
                    role,
                    executable,
                    diagnostics,
                })
            } else {
                Err(BuildError::Failed { role, diagnostics })
            }
        }
        (false, _) => Err(BuildError::Failed { role, diagnostics }),
    }
}

pub fn check(
    project: &NativeProject,
    sdk: &Sdk,
    role: Role,
    options: &BuildOptions,
    mut progress: impl FnMut(BuildEvent<'_>),
) -> Result<Vec<Diagnostic>, BuildError> {
    prepare(project, sdk)?;
    refresh_lock(project, options.locked)?;
    let root = write_root(project, sdk, role)?;
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .arg("check")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("--profile")
        .arg(options.profile.cargo())
        .arg("--message-format=json-diagnostic-rendered-ansi")
        .env("CARGO_TARGET_DIR", sdk.target_dir())
        .current_dir(&sdk.root)
        .stderr(Stdio::inherit());
    dev_features(&mut command, options.profile, role);
    let mut diagnostics = Vec::new();
    let mut finished = None;
    let status = cargo::drive(command, "cargo", options, |said| match said {
        cargo::Said::Event(event) => progress(event),
        cargo::Said::Json(line) => {
            let Ok(parsed) = serde_json::from_str::<CargoLine>(line) else {
                return;
            };
            match parsed.reason.as_str() {
                "compiler-message" => {
                    if let Some(diagnostic) = parsed.message.map(CargoMessage::into_diagnostic) {
                        progress(BuildEvent::Diagnostic(&diagnostic));
                        diagnostics.push(diagnostic);
                    }
                }
                "build-finished" => finished = parsed.success,
                _ => {}
            }
        }
    })?;
    if status.success() && finished != Some(false) {
        Ok(diagnostics)
    } else {
        Err(BuildError::Failed { role, diagnostics })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub name: String,
    pub role: Role,
    pub outcome: Outcome,
    pub message: Option<String>,
    pub location: Option<(PathBuf, u32, u32)>,
    pub output: String,
}

pub const WHOLE_RUN: &str = "(the test run)";

pub enum TestEvent<'a> {
    Build(BuildEvent<'a>),
    Case(&'a TestCase),
    Line(&'a str),
}

pub fn test(
    project: &NativeProject,
    sdk: &Sdk,
    role: Role,
    filter: Option<&str>,
    options: &BuildOptions,
    mut event: impl FnMut(TestEvent<'_>),
) -> Result<Vec<TestCase>, BuildError> {
    prepare(project, sdk)?;
    refresh_lock(project, options.locked)?;
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .arg("test")
        .arg("--manifest-path")
        .arg(project.root.join("Cargo.toml"))
        .arg("--workspace")
        .arg("--message-format=json-diagnostic-rendered-ansi")
        .current_dir(&project.root)
        .env("CARGO_TERM_COLOR", "never")
        .stderr(Stdio::inherit());
    let mut features: Vec<String> = std::iter::once(format!("asterune/{}", role.id()))
        .chain(
            crate::templates::features(&project.runtime.modules_for(Some(role.target())))
                .into_iter()
                .map(|feature| format!("asterune/{feature}")),
        )
        .collect();
    if role != Role::Offline {
        command.arg("--no-default-features");
        features.insert(0, format!("{}/{}", project.package, role.id()));
    }
    command.arg("--features").arg(features.join(","));
    command.arg("--");
    if let Some(filter) = filter {
        command.arg(filter);
    }
    let mut diagnostics = Vec::new();
    let mut cases: Vec<TestCase> = Vec::new();
    let mut reading: Option<usize> = None;
    let mut ran = false;
    let status = cargo::drive(command, "cargo", options, |said| match said {
        cargo::Said::Event(build) => event(TestEvent::Build(build)),
        cargo::Said::Json(line) => {
            if let Ok(parsed) = serde_json::from_str::<CargoLine>(line) {
                if parsed.reason == "compiler-message"
                    && let Some(diagnostic) = parsed.message.map(CargoMessage::into_diagnostic)
                {
                    event(TestEvent::Build(BuildEvent::Diagnostic(&diagnostic)));
                    diagnostics.push(diagnostic);
                }
                return;
            }
            event(TestEvent::Line(line));
            read_test_line(line, role, &mut cases, &mut reading, &mut ran, &mut event);
        }
    })?;
    if !status.success() && !ran {
        return Err(BuildError::Failed { role, diagnostics });
    }
    if !status.success() && !cases.iter().any(|case| case.outcome == Outcome::Failed) {
        let case = TestCase {
            name: WHOLE_RUN.to_owned(),
            role,
            outcome: Outcome::Failed,
            message: Some(format!(
                "test process exited with {status} before reporting all tests"
            )),
            location: None,
            output: String::new(),
        };
        event(TestEvent::Case(&case));
        cases.push(case);
    }
    Ok(cases)
}

fn read_test_line(
    line: &str,
    role: Role,
    cases: &mut Vec<TestCase>,
    reading: &mut Option<usize>,
    ran: &mut bool,
    event: &mut impl FnMut(TestEvent<'_>),
) {
    if line.starts_with("running ") || line.starts_with("test result:") {
        *ran = true;
        *reading = None;
        return;
    }
    if let Some(rest) = line.strip_prefix("test ")
        && let Some((name, outcome)) = rest.rsplit_once(" ... ")
    {
        let outcome = match outcome.trim() {
            "ok" => Outcome::Passed,
            "FAILED" => Outcome::Failed,
            other if other.starts_with("ignored") => Outcome::Ignored,
            _ => return,
        };
        let case = TestCase {
            name: name.trim().to_owned(),
            role,
            outcome,
            message: None,
            location: None,
            output: String::new(),
        };
        event(TestEvent::Case(&case));
        cases.push(case);
        return;
    }
    if let Some(name) = line
        .strip_prefix("---- ")
        .and_then(|rest| rest.strip_suffix(" stdout ----"))
    {
        *reading = cases.iter().rposition(|case| case.name == name);
        return;
    }
    if line == "failures:" || line.starts_with("failures:") {
        *reading = None;
        return;
    }
    let Some(index) = *reading else {
        return;
    };
    let case = &mut cases[index];
    if let Some((_, at)) = line.split_once("panicked at ") {
        let at = at.trim_end_matches(':');
        let mut parts = at.rsplitn(3, ':');
        let column = parts.next().and_then(|part| part.parse().ok());
        let line_number = parts.next().and_then(|part| part.parse().ok());
        if let (Some(column), Some(line_number), Some(file)) = (column, line_number, parts.next()) {
            case.location = Some((PathBuf::from(file), line_number, column));
        }
    } else if case.location.is_some() && case.message.is_none() && !line.trim().is_empty() {
        case.message = Some(line.to_owned());
    } else if case.message.is_some() && !line.starts_with("note:") && !line.trim().is_empty() {
        let message = case.message.as_mut().expect("some");
        message.push('\n');
        message.push_str(line);
    }
    case.output.push_str(line);
    case.output.push('\n');
}

pub fn describe(executable: &Path) -> Result<String, BuildError> {
    let out = asterune_platform::fs::temp_dir().join(format!(
        "asterune-describe-{}-{}.json",
        asterune_platform::process_id(),
        asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    let status = Command::new(executable)
        .arg("--describe")
        .arg(&out)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            BuildError::Cargo(format!("cannot start {}: {error}", executable.display()))
        })?;
    let text = asterune_platform::fs::read_to_string(&out);
    let _ = asterune_platform::fs::remove_file(&out);
    match (status.status.success(), text) {
        (true, Ok(text)) => Ok(text),
        _ => Err(BuildError::Project(format!(
            "{} did not describe itself: {}",
            executable.display(),
            String::from_utf8_lossy(&status.stderr).trim()
        ))),
    }
}

pub fn scaffold(package: &str, split: bool) -> BTreeMap<PathBuf, String> {
    let asterune = format!("asterune = {:?}", asterune_requirement());
    let mut files = BTreeMap::new();
    let features = if split {
        format!(
            "default = [\"offline\"]\n\
             client = [\"asterune/client\", \"dep:{package}-client\"]\n\
             server = [\"asterune/server\", \"dep:{package}-server\"]\n\
             offline = [\"asterune/offline\", \"dep:{package}-client\", \"dep:{package}-server\"]\n"
        )
    } else {
        "default = [\"offline\"]\nclient = [\"asterune/client\"]\nserver = [\"asterune/server\"]\noffline = [\"asterune/offline\"]\n".to_owned()
    };
    let parts = if split {
        format!(
            "{package}-shared = {{ path = \"../{package}-shared\" }}\n\
             {package}-client = {{ path = \"../{package}-client\", optional = true }}\n\
             {package}-server = {{ path = \"../{package}-server\", optional = true }}\n"
        )
    } else {
        String::new()
    };
    let mut members = vec![format!("{package:?}")];
    if split {
        for part in ["shared", "client", "server"] {
            members.push(format!("\"{package}-{part}\""));
        }
    }
    files.insert(
        PathBuf::from("Cargo.toml"),
        format!(
            "[workspace]\n\
             resolver = \"3\"\n\
             members = [{}]\n\
             exclude = [\".asterune\"]\n",
            members.join(", ")
        ),
    );
    files.insert(
        PathBuf::from(format!("{package}/Cargo.toml")),
        format!(
            "[package]\n\
             name = {package:?}\n\
             version = \"0.1.0\"\n\
             edition = \"2024\"\n\
             publish = false\n\
             \n\
             [features]\n\
             {features}\
             \n\
             [dependencies]\n\
             {asterune}\n\
             {parts}"
        ),
    );
    files.insert(
        PathBuf::from(format!("{package}/build.rs")),
        BUILD_RS.to_owned(),
    );
    let assets_at = if split {
        format!("{package}-shared/src/assets.rs")
    } else {
        format!("{package}/src/assets.rs")
    };
    files.insert(
        PathBuf::from(assets_at.replace("assets.rs", "actions.rs")),
        ACTIONS_RS.to_owned(),
    );
    files.insert(PathBuf::from(assets_at), ASSETS_RS.to_owned());
    if split {
        let module = package.replace('-', "_");
        files.insert(
            PathBuf::from(format!("{package}/src/lib.rs")),
            LIB_SPLIT_RS.replace("{module}", &module),
        );
        for part in ["shared", "client", "server"] {
            files.insert(
                PathBuf::from(format!("{package}-{part}/Cargo.toml")),
                format!(
                    "[package]\nname = \"{package}-{part}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n{asterune}\n"
                ),
            );
            let source = if part == "shared" {
                SIDE_RS.replacen(
                    "use asterune",
                    "pub mod actions;\npub mod assets;\n\nuse asterune",
                    1,
                )
            } else {
                SIDE_RS.to_owned()
            };
            files.insert(
                PathBuf::from(format!("{package}-{part}/src/lib.rs")),
                source,
            );
        }
    } else {
        files.insert(
            PathBuf::from(format!("{package}/src/lib.rs")),
            LIB_RS.to_owned(),
        );
        files.insert(
            PathBuf::from(format!("{package}/src/shared.rs")),
            SIDE_RS.to_owned(),
        );
        files.insert(
            PathBuf::from(format!("{package}/src/client.rs")),
            SIDE_RS.to_owned(),
        );
        files.insert(
            PathBuf::from(format!("{package}/src/server.rs")),
            SIDE_RS.to_owned(),
        );
    }
    files.insert(PathBuf::from(".gitignore"), GITIGNORE.to_owned());
    files
}

pub const GITIGNORE: &str = "/.asterune/\n/.cargo/config.toml\n/target/\n";

const LIB_SPLIT_RS: &str = r#"//! https://asterune.com/docs

use asterune::prelude::*;

pub fn install(app: &mut App) -> Result {
    {module}_shared::install(app)?;
    #[cfg(asterune_client)]
    {module}_client::install(app)?;
    #[cfg(asterune_server)]
    {module}_server::install(app)?;
    Ok(())
}
"#;

pub const BUILD_RS: &str = r#"fn main() {
    println!("cargo::rustc-check-cfg=cfg(asterune_role, values(\"client\", \"server\", \"offline\"))");
    println!("cargo::rustc-check-cfg=cfg(asterune_client)");
    println!("cargo::rustc-check-cfg=cfg(asterune_server)");
    let roles: Vec<&str> = ["client", "server", "offline"]
        .into_iter()
        .filter(|role| std::env::var_os(format!("CARGO_FEATURE_{}", role.to_uppercase())).is_some())
        .collect();
    let role = match roles.as_slice() {
        [role] => *role,
        [] => "offline",
        many => panic!(
            "a build plays one role, and this one has {many:?}: add --no-default-features to pick client or server (asterune build picks one)"
        ),
    };
    println!("cargo::rustc-cfg=asterune_role=\"{role}\"");
    if role != "server" {
        println!("cargo::rustc-cfg=asterune_client");
    }
    if role != "client" {
        println!("cargo::rustc-cfg=asterune_server");
    }
}
"#;

const ACTIONS_RS: &str = "//! Do not edit, autogenerated.\n\n";

const ASSETS_RS: &str = "//! Do not edit, autogenerated.\n\n#![allow(dead_code)]\n";

const LIB_RS: &str = r#"//! https://asterune.com/docs

use asterune::prelude::*;

pub mod actions;
pub mod assets;
mod shared;

#[cfg(asterune_client)]
mod client;

#[cfg(asterune_server)]
mod server;

pub fn install(app: &mut App) -> Result {
    shared::install(app)?;
    #[cfg(asterune_client)]
    client::install(app)?;
    #[cfg(asterune_server)]
    server::install(app)?;
    Ok(())
}
"#;

const SIDE_RS: &str = r#"use asterune::prelude::*;

pub fn install(_app: &mut App) -> Result {
    Ok(())
}
"#;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::runtime::Target;

    pub(crate) fn sdk() -> Sdk {
        Sdk::locate().expect("the source tree is an SDK")
    }

    pub(crate) fn project(name: &str, split: bool) -> PathBuf {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-build-native-{name}-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        asterune_platform::fs::create_dir_all(&root).unwrap();
        for (path, text) in scaffold("game", split) {
            let path = root.join(path);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        }
        asterune_fs::canonicalize(&root).unwrap()
    }

    #[test]
    #[ignore = "builds the engine for two roles"]
    fn client_build_excludes_server_code() {
        let root = project("canary", false);
        let canary = "asterune-leak-canary-7f3a9c";
        let server = root.join("game/src/server.rs");
        let text = asterune_platform::fs::read_to_string(&server).unwrap();
        asterune_platform::fs::write(
            &server,
            text.replacen(
                "pub fn install(",
                &format!("pub static CANARY: &str = {canary:?};\n\npub fn install(",),
                1,
            )
            .replacen(
                "-> Result {",
                "-> Result {\n    println!(\"{}\", std::hint::black_box(CANARY));",
                1,
            ),
        )
        .unwrap();
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Headless, "game")).unwrap();
        let options = BuildOptions::default();
        for (role, expected) in [(Role::Server, true), (Role::Client, false)] {
            let built = build(&project, &sdk(), role, &options, |_| {}).unwrap();
            let found = audit_canaries(&built.executable, &[canary]).unwrap();
            assert_eq!(
                !found.is_empty(),
                expected,
                "the {role} build and the server's canary"
            );
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn code_id_tracks_sources_and_composition() {
        let root = project("code-id", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        prepare(&project, &sdk()).unwrap();
        let first = code_id(&project, Role::Client).unwrap();
        assert!(first.starts_with("sha256:"));
        assert_eq!(
            code_id(&project, Role::Client).unwrap(),
            first,
            "the same sources, the same ID"
        );
        let dir = write_root(&project, &sdk(), Role::Client).unwrap();
        let main = asterune_platform::fs::read_to_string(dir.join("src/main.rs")).unwrap();
        assert!(
            main.contains(&first) && main.contains("run_build"),
            "{main}"
        );
        assert_eq!(
            code_id(&project, Role::Client).unwrap(),
            first,
            "generated roots are not sources"
        );
        let lib = root.join("game/src/lib.rs");
        let text = asterune_platform::fs::read_to_string(&lib).unwrap();
        asterune_platform::fs::write(&lib, format!("{text}\n// an edit\n")).unwrap();
        assert_ne!(
            code_id(&project, Role::Client).unwrap(),
            first,
            "an edit is another build"
        );
        let basic =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Basic3d, "game")).unwrap();
        assert_ne!(
            code_id(&basic, Role::Client).unwrap(),
            code_id(&project, Role::Client).unwrap(),
            "so is another composition"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rust_game_excludes_astra_by_default() {
        let cargo_tree = |dir: &Path, profile: Profile, role: Role| -> Vec<String> {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let run = |offline: bool| {
                let mut cmd = std::process::Command::new(&cargo);
                cmd.arg("tree");
                if offline {
                    cmd.arg("--offline");
                }
                cmd.args(["-e", "normal", "--prefix", "none", "--manifest-path"])
                    .arg(dir.join("Cargo.toml"));
                dev_features(&mut cmd, profile, role);
                cmd.output().expect("cargo tree runs")
            };
            let output = {
                let first = run(true);
                if first.status.success() {
                    first
                } else {
                    run(false)
                }
            };
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        let has_prefix =
            |lines: &[String], prefix: &str| lines.iter().any(|line| line.starts_with(prefix));

        let sdk = sdk();
        let make = |tag: &str, runtime: Runtime| {
            let root = project(tag, false);
            let proj = NativeProject::new(&root, runtime).unwrap();
            (root, proj)
        };
        let (root_full, proj_full) =
            make("no-astra-full", Runtime::rust(crate::Preset::Full, "game"));
        let (root_modding, proj_modding) = {
            let mut rt = Runtime::rust(crate::Preset::Full, "game");
            rt.modules.add.push(crate::Module::Astra);
            make("no-astra-modding", rt)
        };
        let (root_cinema, proj_cinema) = {
            let mut rt = Runtime::rust(crate::Preset::Full, "game");
            rt.modules.add.push(crate::Module::Video);
            make("no-astra-cinema", rt)
        };
        let (root_headless, proj_headless) = make(
            "no-astra-headless",
            Runtime::rust(crate::Preset::Headless, "game"),
        );
        let (root_no_audio, proj_no_audio) = {
            let mut rt = Runtime::rust(crate::Preset::Full, "game");
            rt.modules.remove.push(crate::Module::Audio);
            make("no-astra-silent", rt)
        };
        let (root_still, proj_still) = {
            let mut rt = Runtime::rust(crate::Preset::Full, "game");
            rt.modules
                .remove
                .extend([crate::Module::PhysicsRapier, crate::Module::Characters]);
            make("no-astra-still", rt)
        };
        let (root_basic3d, proj_basic3d) = make(
            "no-astra-basic3d",
            Runtime::rust(crate::Preset::Basic3d, "game"),
        );
        let (root_no_xr, proj_no_xr) = {
            let mut rt = Runtime::rust(crate::Preset::Full, "game");
            rt.modules.remove.push(crate::Module::Xr);
            make("no-astra-no-xr", rt)
        };

        let shipping: Vec<(&str, &NativeProject, Role)> = vec![
            ("full-offline", &proj_full, Role::Offline),
            ("full-client", &proj_full, Role::Client),
            ("full-server", &proj_full, Role::Server),
            ("modding-offline", &proj_modding, Role::Offline),
            ("cinema-offline", &proj_cinema, Role::Offline),
            ("headless-offline", &proj_headless, Role::Offline),
            ("headless-client", &proj_headless, Role::Client),
            ("headless-server", &proj_headless, Role::Server),
            ("no-audio-offline", &proj_no_audio, Role::Offline),
            ("no-audio-client", &proj_no_audio, Role::Client),
            ("no-audio-server", &proj_no_audio, Role::Server),
            ("still-offline", &proj_still, Role::Offline),
            ("still-client", &proj_still, Role::Client),
            ("still-server", &proj_still, Role::Server),
            ("basic3d-client", &proj_basic3d, Role::Client),
            ("no-xr-client", &proj_no_xr, Role::Client),
        ];
        let dev = [
            ("dev-offline", &proj_full, Role::Offline),
            ("dev-client", &proj_full, Role::Client),
            ("dev-server", &proj_full, Role::Server),
        ];
        for proj in [
            &proj_full,
            &proj_modding,
            &proj_cinema,
            &proj_headless,
            &proj_no_audio,
            &proj_still,
            &proj_basic3d,
            &proj_no_xr,
        ] {
            prepare(proj, &sdk).unwrap();
        }
        let trees: std::collections::HashMap<&str, Vec<String>> =
            asterune_platform::thread::scope(|scope| {
                let sdk = &sdk;
                let cargo_tree = &cargo_tree;
                let run = |(key, proj, role), profile| {
                    scope.spawn(move || {
                        let dir = write_root(proj, sdk, role).unwrap();
                        (key, cargo_tree(&dir, profile, role))
                    })
                };
                let handles: Vec<_> = shipping
                    .into_iter()
                    .map(|job| run(job, Profile::Shipping))
                    .chain(dev.into_iter().map(|job| run(job, Profile::Dev)))
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });

        for (key, compresses) in [
            ("full-offline", false),
            ("full-client", false),
            ("dev-offline", true),
            ("dev-client", true),
            ("dev-server", false),
        ] {
            assert_eq!(
                has_prefix(&trees[key], "intel_tex_2"),
                compresses,
                "{key}: only a game being made compresses its pictures"
            );
        }
        for key in ["full-offline", "full-client", "full-server"] {
            assert!(
                !has_prefix(&trees[key], "asterune-luau"),
                "{key} carries no Astra"
            );
        }
        assert!(
            has_prefix(&trees["modding-offline"], "asterune-luau"),
            "a game that adds the astra module has the VM"
        );
        assert!(has_prefix(&trees["full-offline"], "asterune-audio"));
        assert!(
            !has_prefix(&trees["full-offline"], "rav1d"),
            "video is not a presentation module: a game adds it"
        );
        assert!(
            has_prefix(&trees["cinema-offline"], "rav1d"),
            "the decoders"
        );
        for key in [
            "headless-offline",
            "headless-client",
            "headless-server",
            "no-audio-offline",
            "no-audio-client",
            "no-audio-server",
        ] {
            for decoder in ["asterune-audio", "rav1d", "openh264", "opusic-sys"] {
                assert!(
                    !has_prefix(&trees[key], decoder),
                    "{key} of a game without audio and video carries no {decoder}"
                );
            }
        }
        assert!(
            has_prefix(&trees["full-server"], "rapier3d"),
            "the server simulates"
        );
        for key in ["still-offline", "still-client", "still-server"] {
            assert!(
                !has_prefix(&trees[key], "rapier3d"),
                "{key} of a game without physics carries no Rapier"
            );
            assert!(
                has_prefix(&trees[key], "parry3d"),
                "its scene queries keep their geometry"
            );
        }
        assert!(
            has_prefix(&trees["full-client"], "asterune-net-udp"),
            "a client joins a server"
        );
        assert!(
            !has_prefix(&trees["full-offline"], "asterune-net-udp"),
            "an offline build connects to nothing"
        );
        assert!(
            has_prefix(&trees["full-client"], "openxr"),
            "a full client has VR"
        );
        assert!(
            !has_prefix(&trees["full-server"], "openxr"),
            "the server has no VR"
        );
        for key in ["basic3d-client", "no-xr-client"] {
            assert!(
                !has_prefix(&trees[key], "openxr"),
                "{key}: a client without the xr module carries no OpenXR"
            );
        }
        assert!(
            has_prefix(&trees["full-client"], "harfrust"),
            "a client shapes its GUI text"
        );
        for key in ["full-server", "headless-server"] {
            assert!(
                !has_prefix(&trees[key], "harfrust"),
                "the server shapes no text"
            );
        }
        for root in [
            root_full,
            root_modding,
            root_cinema,
            root_headless,
            root_no_audio,
            root_still,
            root_basic3d,
            root_no_xr,
        ] {
            asterune_platform::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn astra_game_skips_native_build() {
        let root = project("astra", false);
        let error = NativeProject::new(&root, Runtime::astra(crate::Preset::Full)).unwrap_err();
        assert!(error.to_string().contains("Astra game"), "{error}");
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn client_render_features_match_preset() {
        let root = project("render-features", false);
        let render = [
            "render-shadows",
            "render-gi",
            "render-reflections",
            "render-atmosphere",
            "render-post",
            "render-terrain",
            "render-water",
            "particles",
        ];
        for (preset, expected) in [
            (crate::Preset::Basic3d, &[][..]),
            (
                crate::Preset::Standard3d,
                &[
                    "render-shadows",
                    "render-atmosphere",
                    "render-post",
                    "render-terrain",
                    "particles",
                ][..],
            ),
            (crate::Preset::Full, &render[..]),
        ] {
            let project = NativeProject::new(&root, Runtime::rust(preset, "game")).unwrap();
            let dir = write_root(&project, &sdk(), Role::Client).unwrap();
            let receipt: serde_json::Value = serde_json::from_str(
                &asterune_platform::fs::read_to_string(dir.join("receipt.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                receipt["digest"],
                project
                    .runtime
                    .receipt(Some(Target::Client))
                    .unwrap()
                    .digest,
                "the root's receipt is the one Studio and the CLI compute"
            );
            let manifest = asterune_platform::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
            let line = manifest
                .lines()
                .find(|line| line.starts_with("asterune = "))
                .unwrap();
            for module in render {
                assert_eq!(
                    line.contains(&format!("\"{module}\"")),
                    expected.contains(&module),
                    "{preset:?}: {module} in {line}"
                );
            }
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn game_dev_profile_optimises_unnamed_dependencies() {
        let sdk = "\n[profile.dev]\nopt-level = 0\n\
                   \n[profile.dev.package.\"*\"]\nopt-level = 0\ndebug = false\n\
                   \n[profile.dev.package.glam]\nopt-level = 2\n\
                   \n[profile.dev.package.naga]\ncodegen-units = 1\nopt-level = 2\n\
                   \n[profile.dev.package.yrs]\nopt-level = 1\n\
                   \n[profile.release.package.glam]\nopt-level = 2\n";
        assert_eq!(
            game_dev_profiles(sdk),
            "\n[profile.dev]\nopt-level = 0\n\
             \n[profile.dev.package.\"*\"]\nopt-level = 2\ndebug = false\n\
             \n[profile.dev.package.naga]\ncodegen-units = 1\nopt-level = 2\n\
             \n[profile.dev.package.yrs]\nopt-level = 1\n\
             \n[profile.release.package.glam]\nopt-level = 2\n"
        );
    }

    #[test]
    fn role_roots_inherit_sdk_patches_and_profiles() {
        let root = project("roots", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        for role in Role::ALL {
            let dir = write_root(&project, &sdk(), role).unwrap();
            let manifest = asterune_platform::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
            assert!(
                manifest.contains(&format!("name = \"{}\"", project.root_crate(role))),
                "{manifest}"
            );
            assert!(
                manifest.contains(&format!("features = [\"{role}\"]")),
                "{manifest}"
            );
            assert!(
                manifest.contains("[workspace]"),
                "a root is its own workspace"
            );
            assert!(
                manifest.contains("[profile.shipping]"),
                "the SDK's profiles come along"
            );
            assert!(
                manifest.contains("[profile.dev.package.\"*\"]\nopt-level = 2\n"),
                "dependencies are optimised: {manifest}"
            );
            assert!(manifest.contains("[patch.crates-io]"), "and its patches");
            assert!(
                manifest
                    .contains("[profile.dev.package.\"game\"]\nopt-level = 0\ndebug = \"full\""),
                "the game's own code builds unoptimised and debuggable: {manifest}"
            );
            assert!(
                dir.join("Cargo.lock").is_file(),
                "it builds from the project's lock file"
            );
            let main = asterune_platform::fs::read_to_string(dir.join("src/main.rs")).unwrap();
            assert!(main.contains("asterune::run_build(install, CODE_ID)"));
            assert!(main.contains("    game::install(app)\n"));
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_crates_resolve_in_all_roots() {
        let root = project("package-crates", false);
        let grapple = root.join("vendor/grapple");
        asterune_platform::fs::create_dir_all(grapple.join("rust/src")).unwrap();
        asterune_platform::fs::write(
            grapple.join("rust/Cargo.toml"),
            "[package]\nname = \"me-grapple\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        asterune_platform::fs::write(
            root.join("asterune.lock"),
            r#"{ "format": 1, "packages": [
                { "name": "@me/grapple", "version": "1.0.0", "source": { "path": "vendor/grapple" },
                  "hash": "blake3:0", "dependencies": [] },
                { "name": "@me/astra-only", "version": "1.0.0", "source": { "path": "vendor/none" },
                  "hash": "blake3:0", "dependencies": [] } ] }"#,
        )
        .unwrap();
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        let sdk = sdk();
        let crates = packages::package_crates(&project, &sdk).unwrap();
        assert_eq!(crates.len(), 1, "only packages with a crate");
        assert_eq!(crates[0].key, "pkg_me_grapple");
        let dir = write_root(&project, &sdk, Role::Server).unwrap();
        let manifest = asterune_platform::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains("pkg_me_grapple = { package = \"me-grapple\""),
            "{manifest}"
        );
        assert!(
            manifest.contains("features = [\"server\"] }\n"),
            "{manifest}"
        );
        let main = asterune_platform::fs::read_to_string(dir.join("src/main.rs")).unwrap();
        assert!(
            main.contains("    pkg_me_grapple::install(app)?;\n    game::install(app)"),
            "{main}"
        );
        assert!(
            !packages::sync_gameplay_dependencies(&project, &crates).unwrap(),
            "the build brought the gameplay package in step"
        );
        let gameplay = asterune_platform::fs::read_to_string(root.join("game/Cargo.toml")).unwrap();
        assert_eq!(gameplay.matches("pkg_me_grapple").count(), 1, "{gameplay}");
        assert!(packages::sync_gameplay_dependencies(&project, &[]).unwrap());
        let gameplay = asterune_platform::fs::read_to_string(root.join("game/Cargo.toml")).unwrap();
        assert!(
            !gameplay.contains("pkg_me_grapple"),
            "removed with the package"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moved_project_builds_with_package_crates() {
        let first = project("moved-from", false);
        let grapple = first.join("vendor/grapple");
        asterune_platform::fs::create_dir_all(grapple.join("rust/src")).unwrap();
        asterune_platform::fs::write(
            grapple.join("rust/Cargo.toml"),
            "[package]\nname = \"me-grapple\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        asterune_platform::fs::write(
            first.join("asterune.lock"),
            r#"{ "format": 1, "packages": [
                { "name": "@me/grapple", "version": "1.0.0", "source": { "path": "vendor/grapple" },
                  "hash": "blake3:0", "dependencies": [] } ] }"#,
        )
        .unwrap();
        let sdk = sdk();
        let project =
            NativeProject::new(&first, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        let crates = packages::package_crates(&project, &sdk).unwrap();
        assert!(packages::sync_gameplay_dependencies(&project, &crates).unwrap());

        let moved = first.with_file_name(format!(
            "asterune-build-native-moved-to-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&moved);
        asterune_platform::fs::rename(&first, &moved).unwrap();
        let project =
            NativeProject::new(&moved, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        write_root(&project, &sdk, Role::Offline).unwrap();
        let gameplay =
            asterune_platform::fs::read_to_string(moved.join("game/Cargo.toml")).unwrap();
        let line = gameplay
            .lines()
            .find(|line| line.starts_with("pkg_me_grapple = "))
            .unwrap_or_else(|| panic!("the gameplay package needs the crate: {gameplay}"));
        let path = line
            .split("path = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        assert!(
            moved.join("game").join(path).join("Cargo.toml").is_file(),
            "the gameplay package names the crate where it is now: {line}"
        );

        let android = android::write_root(&project, &sdk, Role::Offline).unwrap();
        let manifest = asterune_platform::fs::read_to_string(android.join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains("pkg_me_grapple = { package = \"me-grapple\"")
                && manifest.contains("features = [\"offline\"] }\n"),
            "Android builds the crate for its role: {manifest}"
        );
        let lib = asterune_platform::fs::read_to_string(android.join("src/lib.rs")).unwrap();
        assert!(
            lib.contains("    pkg_me_grapple::install(app)?;\n    game::install(app)")
                && lib.contains("asterune::android::run(app, install, CODE_ID)"),
            "and installs it before the game: {lib}"
        );
        asterune_platform::fs::remove_dir_all(moved).unwrap();
    }

    #[test]
    fn split_crates_require_matching_role() {
        let root = project("split", true);
        let manifest = asterune_platform::fs::read_to_string(root.join("game/Cargo.toml")).unwrap();
        assert!(
            manifest.contains("client = [\"asterune/client\", \"dep:game-client\"]"),
            "{manifest}"
        );
        assert!(
            manifest.contains("server = [\"asterune/server\", \"dep:game-server\"]"),
            "{manifest}"
        );
        assert!(manifest.contains("game-server = { path = \"../game-server\", optional = true }"));
        assert!(root.join("game-shared/src/lib.rs").is_file());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn role_cfg_defaults_to_offline_and_rejects_conflicts() {
        assert!(BUILD_RS.contains("cargo::rustc-check-cfg=cfg(asterune_role"));
        assert!(BUILD_RS.contains("cargo::rustc-check-cfg=cfg(asterune_client)"));
        assert!(BUILD_RS.contains("cargo::rustc-check-cfg=cfg(asterune_server)"));
        assert!(BUILD_RS.contains("[] => \"offline\""), "no role is offline");
        assert!(BUILD_RS.contains("a build plays one role"));
    }

    #[test]
    fn new_game_builds_with_plain_cargo() {
        let files = scaffold("game", false);
        let manifest = &files[Path::new("game/Cargo.toml")];
        assert!(
            manifest.contains(&format!("asterune = {:?}", asterune_requirement())),
            "{manifest}"
        );
        assert!(!manifest.contains("path"), "no machine's path: {manifest}");
        assert!(manifest.contains("default = [\"offline\"]"), "{manifest}");
        let workspace = &files[Path::new("Cargo.toml")];
        assert!(workspace.contains("members = [\"game\"]"), "{workspace}");
        assert!(
            workspace.contains("exclude = [\".asterune\"]"),
            "{workspace}"
        );
        let ignored = &files[Path::new(".gitignore")];
        assert!(ignored.contains("/.cargo/config.toml"), "{ignored}");
        assert!(
            !ignored.contains("Cargo.lock"),
            "the lock file is committed"
        );
        let lib = &files[Path::new("game/src/lib.rs")];
        assert!(
            lib.contains("#[cfg(asterune_server)]\nmod server;"),
            "{lib}"
        );
        assert!(lib.contains("pub mod assets;"), "{lib}");
        assert!(files.contains_key(Path::new("game/src/assets.rs")));
        let split = scaffold("game", true);
        assert!(split[Path::new("game-shared/src/lib.rs")].contains("pub mod assets;"));
        assert!(split.contains_key(Path::new("game-shared/src/assets.rs")));
        assert!(split[Path::new("Cargo.toml")].contains("\"game-server\""));
        assert!(split[Path::new("game-server/Cargo.toml")].contains(&asterune_requirement()));
    }

    #[test]
    fn prepare_writes_local_cargo_config_and_lockfile() {
        let root = project("prepare", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        prepare(&project, &sdk()).unwrap();
        let config =
            asterune_platform::fs::read_to_string(root.join(".cargo/config.toml")).unwrap();
        assert!(config.starts_with(CONFIG_MARK), "{config}");
        let patch = format!(
            "asterune = {{ path = {} }}",
            toml_string(&sdk().root.join("crates/asterune"))
        );
        assert!(config.contains(&patch), "{config}");
        assert_eq!(
            config.matches("[patch.crates-io]").count(),
            1,
            "one table: {config}"
        );
        assert!(config.contains("target-dir = "), "{config}");
        assert!(config.contains("[profile.dev.package.\"*\"]"), "{config}");
        assert!(
            config.contains("[profile.dev.package.\"game\"]"),
            "{config}"
        );
        assert!(root.join("Cargo.lock").is_file(), "the lock file starts");
        let dir = write_root(&project, &sdk(), Role::Client).unwrap();
        let role = asterune_platform::fs::read_to_string(dir.join("Cargo.lock")).unwrap();
        let shared = asterune_platform::fs::read_to_string(root.join("Cargo.lock")).unwrap();
        for block in role.split("\n[[package]]\n").skip(1) {
            let head: String = block.lines().take(2).collect::<Vec<_>>().join("\n");
            assert!(
                head.starts_with("name = \"game") || shared.contains(&head),
                "every version the role locks is the project's: {head}"
            );
        }
        let manifest = asterune_platform::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains("default-features = false, features = [\"client\"]"),
            "{manifest}"
        );
        assert!(
            manifest.contains(&patch),
            "the root patches it too: {manifest}"
        );
        asterune_platform::fs::write(root.join(".cargo/config.toml"), "[build]\njobs = 2\n")
            .unwrap();
        prepare(&project, &sdk()).unwrap();
        assert_eq!(
            asterune_platform::fs::read_to_string(root.join(".cargo/config.toml")).unwrap(),
            "[build]\njobs = 2\n"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn libtest_output_is_read_into_cases() {
        let mut cases = Vec::new();
        let mut reading = None;
        let mut ran = false;
        let mut seen = 0;
        for line in [
            "running 2 tests",
            "test tests::passes ... ok",
            "test tests::fails ... FAILED",
            "",
            "failures:",
            "",
            "---- tests::fails stdout ----",
            "",
            "thread 'tests::fails' (4242) panicked at game/src/lib.rs:47:9:",
            "assertion `left == right` failed",
            "  left: 1",
            " right: 2",
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
            "",
            "failures:",
            "    tests::fails",
            "test result: FAILED. 1 passed; 1 failed; 0 ignored",
        ] {
            read_test_line(
                line,
                Role::Offline,
                &mut cases,
                &mut reading,
                &mut ran,
                &mut |event| {
                    if matches!(event, TestEvent::Case(_)) {
                        seen += 1;
                    }
                },
            );
        }
        assert!(ran);
        assert_eq!(seen, 2);
        assert_eq!(cases[0].outcome, Outcome::Passed);
        let failed = &cases[1];
        assert_eq!(failed.outcome, Outcome::Failed);
        assert_eq!(
            failed.location,
            Some((PathBuf::from("game/src/lib.rs"), 47, 9))
        );
        assert_eq!(
            failed.message.as_deref(),
            Some("assertion `left == right` failed\n  left: 1\n right: 2")
        );
    }

    #[test]
    fn dep_info_names_inputs() {
        let text = "/t/debug/game-offline: /p/game/src/lib.rs /p/my\\ data/level.json \\\n /sdk/crates/a.rs\n\n/p/game/src/lib.rs:\n";
        assert_eq!(
            dep_info(text),
            [
                PathBuf::from("/p/game/src/lib.rs"),
                PathBuf::from("/p/my data/level.json"),
                PathBuf::from("/sdk/crates/a.rs"),
            ]
        );
    }

    #[test]
    fn build_inputs_exclude_deleted_files() {
        let root = project("inputs-gone", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        let target = root.join("target-of-test");
        asterune_platform::fs::create_dir_all(target.join("debug")).unwrap();
        let gone = root.join("game/src/old_name.rs");
        asterune_platform::fs::write(
            target.join(format!("debug/{}.d", project.root_crate(Role::Offline))),
            format!(
                "x: {} {}\n",
                root.join("game/src/lib.rs").display(),
                gone.display()
            ),
        )
        .unwrap();
        let inputs = inputs_in(&project, &sdk().root, &target);
        assert!(!inputs.contains(&gone), "{inputs:?}");
        assert!(inputs.contains(&root.join("game/src/lib.rs")));
    }

    #[test]
    fn role_inputs_match_last_build() {
        let root = project("role-inputs", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        let target = root.join("target-of-test");
        asterune_platform::fs::create_dir_all(target.join("debug")).unwrap();
        let lib = root.join("game/src/lib.rs");
        let client = root.join("game/src/client.rs");
        asterune_platform::fs::write(
            target.join(format!("debug/{}.d", project.root_crate(Role::Server))),
            format!("x: {}\n", lib.display()),
        )
        .unwrap();
        let server = role_inputs(&project, &sdk().root, &target, Role::Server);
        assert!(server.contains(&lib));
        assert!(
            !server.contains(&client),
            "only the client compiles it: {server:?}"
        );
        assert!(
            server.contains(&root.join("Cargo.toml")),
            "the manifests always"
        );
        let unbuilt = role_inputs(&project, &sdk().root, &target, Role::Client);
        assert!(unbuilt.contains(&client), "never built: every input");
    }

    #[test]
    fn sdk_paths_are_escaped_toml_strings() {
        let base = asterune_platform::fs::temp_dir().join(format!(
            "asterune-build-toml-{}",
            asterune_platform::process_id()
        ));
        let root = base.join("sdk\\with");
        asterune_platform::fs::create_dir_all(root.join("crates/asterune")).unwrap();
        asterune_platform::fs::write(root.join("crates/asterune/Cargo.toml"), "").unwrap();
        asterune_platform::fs::write(root.join("Cargo.lock"), "").unwrap();
        asterune_platform::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\n\n[patch.crates-io]\nx = { path = \"vendor/x\" }\n",
        )
        .unwrap();
        let sdk = Sdk::at(&root).unwrap();
        let sections = with_asterune_patch(&sdk_sections(&sdk).unwrap(), &sdk);
        let escaped = |path: &str| {
            sdk.root
                .join(path)
                .display()
                .to_string()
                .replace('\\', "\\\\")
        };
        assert!(
            sections.contains(&format!("x = {{ path = \"{}\" }}", escaped("vendor/x"))),
            "{sections}"
        );
        assert!(
            sections.contains(&format!(
                "asterune = {{ path = \"{}\" }}",
                escaped("crates/asterune")
            )),
            "{sections}"
        );
        assert_eq!(toml_string(Path::new("C:\\a \"b\"")), r#""C:\\a \"b\"""#);
        let _ = asterune_platform::fs::remove_dir_all(&base);
    }

    fn project_named(tag: &str) -> NativeProject {
        let root = project(tag, false);
        NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap()
    }

    #[test]
    fn build_inputs_include_sources_and_prior_reads() {
        let root = project("inputs", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        let level = root.join("game/level.json");
        asterune_platform::fs::write(&level, "{}").unwrap();
        let assets = root.join("game/assets");
        asterune_platform::fs::create_dir_all(assets.join("sounds")).unwrap();
        asterune_platform::fs::create_dir_all(assets.join("target")).unwrap();
        let sound = assets.join("sounds/step.ogg");
        asterune_platform::fs::write(&sound, "").unwrap();
        asterune_platform::fs::write(assets.join("target/out.bin"), "").unwrap();
        let before = build_inputs(&project, &sdk());
        assert!(before.contains(&root.join("game/src/lib.rs")));
        assert!(!before.contains(&level), "not read by any build yet");
        let target = root.join("target-of-test");
        asterune_platform::fs::create_dir_all(target.join("debug")).unwrap();
        asterune_platform::fs::write(
            target.join("debug/game-offline.d"),
            "x: /elsewhere/game/src/lib.rs\n",
        )
        .unwrap();
        asterune_platform::fs::write(
            target.join(format!("debug/{}.d", project.root_crate(Role::Offline))),
            format!(
                "x: {} {} {} {}\n",
                level.display(),
                assets.display(),
                sdk().root.join("crates/asterune/src/lib.rs").display(),
                root.join(".asterune/build/offline/src/main.rs").display()
            ),
        )
        .unwrap();
        let after = inputs_in(&project, &sdk().root, &target);
        assert!(after.contains(&level), "what it read: {after:?}");
        assert!(
            after.contains(&sound),
            "a watched folder's files: {after:?}"
        );
        assert!(!after.contains(&assets), "the folder itself is not a file");
        assert!(
            !after.contains(&assets.join("target/out.bin")),
            "build output"
        );
        assert!(
            !after.contains(&PathBuf::from("/elsewhere/game/src/lib.rs")),
            "another project's"
        );
        let other = project_named("inputs-other");
        assert_ne!(
            other.root_crate(Role::Offline),
            project.root_crate(Role::Offline),
            "two games called `game` build to two executables"
        );
        assert!(
            !after
                .iter()
                .any(|path| path.starts_with(&sdk().root) && !path.starts_with(&root))
        );
        assert!(
            !after
                .iter()
                .any(|path| path.starts_with(root.join(".asterune")))
        );
        let fingerprint = inputs_fingerprint(&before);
        asterune_platform::fs::write(root.join("game/src/lib.rs"), "// edited\n").unwrap();
        assert_ne!(
            inputs_fingerprint(&before),
            fingerprint,
            "an edit is a change"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn role_lock_prefers_project_versions_over_sdk() {
        let project = "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n\n[[package]]\nname = \"game\"\nversion = \"0.1.0\"\n";
        let sdk = "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"0.9.0\"\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n\n[[package]]\nname = \"openxr\"\nversion = \"0.19.0\"\n";
        let seeded = seed_lock(project, sdk);
        assert_eq!(
            seeded.matches("name = \"a\"\nversion = \"1.0.0\"").count(),
            1,
            "{seeded}"
        );
        assert!(seeded.contains("name = \"openxr\""), "{seeded}");
        assert!(seeded.contains("name = \"game\""), "{seeded}");
        assert!(seeded.starts_with("version = 4\n"), "{seeded}");
    }

    #[test]
    fn editor_settings_fill_only_missing_keys() {
        let root = project("editors", false);
        let project =
            NativeProject::new(&root, Runtime::rust(crate::Preset::Full, "game")).unwrap();
        asterune_platform::fs::create_dir_all(root.join(".vscode")).unwrap();
        asterune_platform::fs::write(
            root.join(".vscode/settings.json"),
            "{ \"editor.tabSize\": 2, \"rust-analyzer.cargo.targetDir\": false }",
        )
        .unwrap();
        asterune_platform::fs::create_dir_all(root.join(".zed")).unwrap();
        asterune_platform::fs::write(root.join(".zed/settings.json"), "// mine\n{}").unwrap();
        editor_settings(&project).unwrap();
        let vscode: serde_json::Value = serde_json::from_str(
            &asterune_platform::fs::read_to_string(root.join(".vscode/settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(vscode["editor.tabSize"], 2);
        assert_eq!(
            vscode["rust-analyzer.cargo.targetDir"], false,
            "theirs stays"
        );
        assert_eq!(
            vscode["rust-analyzer.linkedProjects"][0],
            ".asterune/build/offline/Cargo.toml"
        );
        assert_eq!(
            asterune_platform::fs::read_to_string(root.join(".zed/settings.json")).unwrap(),
            "// mine\n{}"
        );
        asterune_platform::fs::remove_file(root.join(".zed/settings.json")).unwrap();
        editor_settings(&project).unwrap();
        let zed: serde_json::Value = serde_json::from_str(
            &asterune_platform::fs::read_to_string(root.join(".zed/settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            zed["lsp"]["rust-analyzer"]["initialization_options"]["cargo"]["targetDir"],
            true
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}

pub fn stage(executable: &Path) -> std::io::Result<PathBuf> {
    let file = executable.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "not an executable path")
    })?;
    let stem = executable
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = executable.parent().unwrap_or(Path::new("."));
    let runs = parent.join("asterune-run");
    asterune_platform::fs::create_dir_all(&runs)?;
    let prefix = format!("{stem}-");
    let mut versions: Vec<u64> = asterune_platform::fs::read_dir(&runs)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&prefix)?.parse().ok()
        })
        .collect();
    versions.sort_unstable();
    let next = versions.last().map_or(1, |last| last + 1);
    let folder = runs.join(format!("{prefix}{next}"));
    asterune_platform::fs::create_dir_all(&folder)?;
    let staged = folder.join(file);
    let linked = !cfg!(windows) && asterune_platform::fs::hard_link(executable, &staged).is_ok();
    if !linked {
        asterune_platform::fs::copy(executable, &staged)?;
    }
    let keep = versions.last().copied();
    for version in versions {
        if Some(version) != keep {
            let _ = asterune_platform::fs::remove_dir_all(runs.join(format!("{prefix}{version}")));
        }
    }
    Ok(staged)
}

#[cfg(test)]
mod stage_tests {
    #[test]
    fn staging_replaces_previous_directory() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-stage-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        asterune_platform::fs::create_dir_all(&root).unwrap();
        let built = root.join("game-offline");
        asterune_platform::fs::write(&built, b"one").unwrap();
        let first = super::stage(&built).unwrap();
        asterune_platform::fs::remove_file(&built).unwrap();
        asterune_platform::fs::write(&built, b"two").unwrap();
        let second = super::stage(&built).unwrap();
        let third = super::stage(&built).unwrap();
        assert_ne!(first, second);
        assert_eq!(asterune_platform::fs::read(&second).unwrap(), b"two");
        assert_eq!(asterune_platform::fs::read(&built).unwrap(), b"two");
        assert!(!first.exists(), "the oldest copy went");
        assert!(
            second.exists(),
            "the one before stays: it may still be running"
        );
        assert!(third.exists());
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}
