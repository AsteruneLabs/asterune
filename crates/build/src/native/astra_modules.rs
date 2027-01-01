use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::{
    BuildError, BuildEvent, BuildOptions, CargoLine, CargoMessage, Diagnostic, Sdk, cargo, desktop,
    io,
};

pub const SOURCE_DIR: &str = "native";
pub const OUTPUT_DIR: &str = ".asterune/native";
pub const LIST_FILE: &str = "modules.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSource {
    pub name: String,
    pub dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltModule {
    pub name: String,
    pub library: PathBuf,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astra_type: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ModuleList {
    modules: Vec<BuiltModule>,
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn discover(project_root: &Path) -> Result<Vec<ModuleSource>, BuildError> {
    let source = project_root.join(SOURCE_DIR);
    let entries = match asterune_platform::fs::read_dir(&source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io(&source)(error)),
    };
    let mut modules = Vec::new();
    for entry in entries {
        let dir = entry.map_err(io(&source))?.path();
        if !asterune_platform::fs::is_file(dir.join("Cargo.toml")) {
            continue;
        }
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !valid_name(&name) {
            return Err(BuildError::Project(format!(
                "{}: a native module's folder name is lowercase letters, digits, - and _, starting with a letter",
                dir.display()
            )));
        }
        modules.push(ModuleSource { name, dir });
    }
    modules.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(modules)
}

pub fn scaffold(name: &str) -> BTreeMap<PathBuf, String> {
    let package = name.replace('-', "_");
    let requirement = super::asterune_requirement();
    let mut files = BTreeMap::new();
    files.insert(
        PathBuf::from("Cargo.toml"),
        format!(
            "[package]\n\
             name = \"{package}\"\n\
             version = \"0.1.0\"\n\
             edition = \"2024\"\n\
             publish = false\n\
             \n\
             [lib]\n\
             # cdylib is what the game loads; rlib lets `cargo test` run its tests.\n\
             crate-type = [\"cdylib\", \"rlib\"]\n\
             \n\
             [dependencies]\n\
             # Asterune points this at its SDK when it builds the module.\n\
             asterune-luau-native = \"{requirement}\"\n\
             \n\
             # Its own workspace, wherever the project is.\n\
             [workspace]\n"
        ),
    );
    files.insert(
        PathBuf::from("src/lib.rs"),
        format!(
            "//! The `{name}` native module: `require(\"@native/{name}\")` in the game's scripts.\n\
             //! Arguments and results are numbers, booleans, strings, buffers, Option, Vec,\n\
             //! string-keyed maps, Vector3, Transform, Color, Instance and Result (an Err is a\n\
             //! Astra error). Each function also has a yielding `…Async` twin that runs on a\n\
             //! worker thread; one that takes `game: &mut Game` reaches the scene instead.\n\
             \n\
             use asterune_luau_native::astra_export;\n\
             \n\
             /// An example: replace it with your own functions.\n\
             #[astra_export]\n\
             fn add(a: f64, b: f64) -> f64 {{\n    a + b\n}}\n\
             \n\
             asterune_luau_native::module!();\n"
        ),
    );
    files.insert(PathBuf::from(".gitignore"), "/target\n".to_owned());
    files
}

pub fn create(project_root: &Path, name: &str) -> Result<PathBuf, BuildError> {
    if !valid_name(name) {
        return Err(BuildError::Project(format!(
            "'{name}' is not a module name: lowercase letters, digits, - and _, starting with a letter"
        )));
    }
    let dir = project_root.join(SOURCE_DIR).join(name);
    if asterune_platform::fs::exists(&dir) {
        return Err(BuildError::Project(format!(
            "{} already exists",
            dir.display()
        )));
    }
    for (path, text) in scaffold(name) {
        let path = dir.join(path);
        asterune_platform::fs::create_dir_all(path.parent().expect("a folder"))
            .map_err(io(&path))?;
        asterune_platform::fs::write(&path, text).map_err(io(&path))?;
    }
    Ok(dir)
}

fn library_extension(target: Option<desktop::Desktop>) -> &'static str {
    let os = target.map_or(std::env::consts::OS, |target| {
        if target.key().starts_with("windows") {
            "windows"
        } else if target.key().starts_with("macos") {
            "macos"
        } else {
            "linux"
        }
    });
    match os {
        "windows" => "dll",
        "macos" => "dylib",
        _ => "so",
    }
}

fn target_key(target: Option<desktop::Desktop>) -> &'static str {
    target
        .or_else(desktop::Desktop::host)
        .map_or("host", desktop::Desktop::key)
}

pub fn build_all(
    project_root: &Path,
    sdk: &Sdk,
    options: &BuildOptions,
    mut progress: impl FnMut(&str, BuildEvent<'_>),
) -> Result<Vec<BuiltModule>, BuildError> {
    let project_root = &asterune_fs::canonicalize(project_root).map_err(io(project_root))?;
    let sources = discover(project_root)?;
    let output = project_root.join(OUTPUT_DIR);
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
    let for_host = cross.is_none();
    let mut built = Vec::new();
    for source in &sources {
        let library = build_one(
            source,
            sdk,
            &output,
            options,
            cross.as_ref(),
            &mut |event| progress(&source.name, event),
        )?;
        let folder = output.join(target_key(options.target));
        asterune_platform::fs::create_dir_all(&folder).map_err(io(&folder))?;
        let file = format!("{}.{}", source.name, library_extension(options.target));
        let copy = folder.join(&file);
        let bytes = asterune_platform::fs::read(&library).map_err(io(&library))?;
        asterune_fs::atomic::write(&copy, &bytes)
            .map_err(|error| BuildError::Io(format!("{}: {error}", copy.display())))?;
        let astra_type = if for_host {
            let module = asterune_luau_native::host::NativeModule::load(&source.name, &copy)
                .map_err(|error| {
                    BuildError::Project(format!("native module '{}': {error}", source.name))
                })?;
            Some(module.astra_type())
        } else {
            None
        };
        built.push(BuiltModule {
            name: source.name.clone(),
            library: copy,
            sha256: asterune_luau_native::host::sha256_hex(&bytes),
            astra_type,
        });
    }
    if for_host {
        write_list(project_root, &built)?;
    }
    Ok(built)
}

fn sdk_patch(sdk: &Sdk) -> String {
    format!(
        "patch.crates-io.asterune-luau-native.path={}",
        super::toml_string(&sdk.root().join("crates/luau-native"))
    )
}

pub fn notices(
    source: &ModuleSource,
    sdk: &Sdk,
    target: desktop::Desktop,
) -> Result<String, BuildError> {
    let collected = crate::licenses::collect(&crate::licenses::Program {
        directory: &source.dir,
        triple: target.triple(),
        features: None,
        config: Some(&sdk_patch(sdk)),
    })?;
    Ok(collected.text)
}

fn build_one(
    source: &ModuleSource,
    sdk: &Sdk,
    output: &Path,
    options: &BuildOptions,
    cross: Option<&desktop::Toolchain>,
    progress: &mut dyn FnMut(BuildEvent<'_>),
) -> Result<PathBuf, BuildError> {
    let lock = source.dir.join("Cargo.lock");
    if !asterune_platform::fs::exists(&lock) {
        asterune_platform::fs::copy(sdk.root().join("Cargo.lock"), &lock).map_err(io(&lock))?;
    }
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
    let patch = sdk_patch(sdk);
    command
        .arg("--manifest-path")
        .arg(source.dir.join("Cargo.toml"))
        .arg("--release")
        .arg("--lib")
        .arg("--config")
        .arg(patch)
        .arg("--message-format=json-diagnostic-rendered-ansi")
        .env("CARGO_TARGET_DIR", output.join("target"))
        .current_dir(sdk.root())
        .stderr(Stdio::inherit());
    let extension = library_extension(options.target);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut library = None;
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
                    if parsed
                        .target
                        .as_ref()
                        .is_some_and(|target| target.kind.iter().any(|kind| kind == "cdylib"))
                    {
                        library = parsed
                            .filenames
                            .into_iter()
                            .find(|file| file.extension().is_some_and(|found| found == extension));
                    }
                }
                "build-finished" => finished = parsed.success,
                _ => {}
            }
        }
    })?;
    match library {
        Some(library) if status.success() && finished != Some(false) => Ok(library),
        None if status.success() && finished != Some(false) => Err(BuildError::Project(format!(
            "{} builds no cdylib: its Cargo.toml needs [lib] crate-type = [\"cdylib\"]",
            source.dir.display()
        ))),
        _ => Err(BuildError::ModuleFailed {
            module: source.name.clone(),
            diagnostics,
        }),
    }
}

fn write_list(project_root: &Path, modules: &[BuiltModule]) -> Result<(), BuildError> {
    let path = project_root.join(OUTPUT_DIR).join(LIST_FILE);
    asterune_platform::fs::create_dir_all(path.parent().expect("a folder")).map_err(io(&path))?;
    let modules = modules
        .iter()
        .map(|module| BuiltModule {
            library: module
                .library
                .strip_prefix(project_root)
                .unwrap_or(&module.library)
                .to_path_buf(),
            ..module.clone()
        })
        .collect();
    let list = ModuleList { modules };
    let text = serde_json::to_string_pretty(&list).expect("plain JSON");
    asterune_fs::atomic::write(&path, format!("{text}\n").as_bytes())
        .map_err(|error| BuildError::Io(format!("{}: {error}", path.display())))
}

pub fn read_list(project_root: &Path) -> Vec<BuiltModule> {
    let path = project_root.join(OUTPUT_DIR).join(LIST_FILE);
    asterune_platform::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ModuleList>(&bytes).ok())
        .map(|list| {
            list.modules
                .into_iter()
                .map(|module| BuiltModule {
                    library: project_root.join(&module.library),
                    ..module
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn astra_declaration(name: &str, astra_type: &str) -> String {
    format!(
        "--!strict\n-- The native module {name} (native/{name}/), as its last build exported it.\n\
         local module: {astra_type} = nil :: any\nreturn module\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_are_require_safe() {
        assert!(valid_name("noise"));
        assert!(valid_name("path-finder_2"));
        assert!(!valid_name("Noise"));
        assert!(!valid_name("2d"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name(""));
    }

    #[test]
    fn discover_lists_packages_in_order() {
        let root = tempfile::tempdir().unwrap();
        for name in ["zeta", "alpha"] {
            create(root.path(), name).unwrap();
        }
        asterune_platform::fs::create_dir_all(root.path().join("native/notes")).unwrap();
        let names: Vec<String> = discover(root.path())
            .unwrap()
            .into_iter()
            .map(|module| module.name)
            .collect();
        assert_eq!(names, ["alpha", "zeta"]);
    }

    #[test]
    fn discover_rejects_bad_folder_name() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("native/Bad Name");
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        asterune_platform::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert!(discover(root.path()).is_err());
    }

    #[test]
    fn create_rejects_existing_module() {
        let root = tempfile::tempdir().unwrap();
        create(root.path(), "noise").unwrap();
        assert!(create(root.path(), "noise").is_err());
    }

    #[test]
    #[ignore = "runs cargo and needs its registry: cargo test -p asterune-build -- --ignored native_module"]
    fn native_module_builds_loads_and_calls() {
        let root = tempfile::tempdir().unwrap();
        let dir = create(root.path(), "math-kit").unwrap();
        asterune_platform::fs::write(
            dir.join("src/lib.rs"),
            "use asterune_luau_native::astra_export;\n\
             #[astra_export]\nfn hypot(x: f64, y: f64) -> f64 { (x * x + y * y).sqrt() }\n\
             #[astra_export]\nfn bump(game: &mut asterune_luau_native::Game, target: asterune_luau_native::Instance) -> Result<f64, String> {\n\
                 let x: f64 = game.get(target, \"X\")?;\n\
                 game.set(target, \"X\", x + 1.0)?;\n\
                 Ok(x + 1.0)\n\
             }\n\
             asterune_luau_native::module!();\n",
        )
        .unwrap();
        let sdk = Sdk::locate().unwrap();
        let options = BuildOptions {
            status: super::super::CargoStatus::Events,
            ..BuildOptions::default()
        };
        let built = build_all(root.path(), &sdk, &options, |_, _| {}).unwrap();
        assert_eq!(built.len(), 1);
        assert_eq!(
            built[0].astra_type.as_deref(),
            Some(
                "{ bump: (target: Instance) -> number, hypot: (x: number, y: number) -> number, \
                 hypotAsync: (x: number, y: number) -> number }"
            )
        );
        assert_eq!(read_list(root.path()), built);
        let module = asterune_luau_native::host::NativeModule::load_checked(
            "math-kit",
            &built[0].library,
            Some(&built[0].sha256),
        )
        .unwrap();
        use asterune_luau_native::Value;
        let answer = module
            .call("hypot", vec![Value::Number(3.0), Value::Number(4.0)], None)
            .unwrap();
        assert_eq!(answer, Value::Number(5.0));
        let mut asked = Vec::new();
        let mut requests = |request: Value| {
            asked.push(request);
            Ok(if asked.len() == 1 {
                Value::Number(41.0)
            } else {
                Value::Nil
            })
        };
        let target = Value::Instance(asterune_luau_native::Instance(9));
        let bumped = module
            .call("bump", vec![target.clone()], Some(&mut requests))
            .unwrap();
        assert_eq!(bumped, Value::Number(42.0));
        let text = |value: &str| Value::String(value.as_bytes().to_vec());
        assert_eq!(
            asked[1],
            Value::Array(vec![text("set"), target, text("X"), Value::Number(42.0)])
        );
        assert!(
            module.call("bump", vec![Value::Nil], None).is_err(),
            "no game off the frame's thread"
        );
        assert!(
            asterune_luau_native::host::NativeModule::load_checked(
                "math-kit",
                &built[0].library,
                Some("00")
            )
            .is_err(),
            "a library whose hash differs is refused"
        );
    }
}
