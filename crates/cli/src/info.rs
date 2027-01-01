use std::path::Path;

use anyhow::Result;
use asterune_build::native::{NativeProject, Profile, Role, Sdk};
use asterune_build::{Group, Module};

use crate::args::Matches;
use crate::project;
use crate::ui::style;
use crate::ui::widgets::{self, Table};
use crate::ui::{self, text};
use crate::{help, outln};

struct RoleBuild {
    role: Role,
    built: Option<(std::time::SystemTime, u64)>,
}

fn role_builds(dir: &Path) -> Vec<RoleBuild> {
    let (Ok(project), Ok(sdk)) = (NativeProject::open(dir), Sdk::locate()) else {
        return Vec::new();
    };
    Role::ALL
        .iter()
        .map(|&role| {
            let executable = sdk
                .target_dir()
                .join(Profile::Dev.directory())
                .join(project.executable_name(role));
            let built = std::fs::metadata(&executable)
                .ok()
                .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
            RoleBuild { role, built }
        })
        .collect()
}

fn git_branch(dir: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|branch| !branch.is_empty())
}

pub fn info(m: &Matches) -> Result<()> {
    let dir = m.project_dir(true);
    let manifest = project::manifest_json(&dir)?;
    let runtime = project::runtime_of(&dir)?;
    let game = asterune_game_core::game::read_manifest(&dir).ok();
    let receipt = runtime.receipt(None).ok();
    let lock = asterune_game_core::packages::Lock::read(&dir)
        .ok()
        .flatten();
    let direct = asterune_game_core::packages::project_requirements(&dir).unwrap_or_default();
    let rust = runtime.language.id() == "rust";
    let builds = if rust { role_builds(&dir) } else { Vec::new() };
    let sessions = project::sessions(&dir);
    let name = project::name(&dir);
    let root = asterune_fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());

    if m.has("json") {
        let scenes: Vec<serde_json::Value> = game
            .as_ref()
            .map(|game| {
                game.scenes
                    .iter()
                    .map(|scene| serde_json::json!({ "key": scene.key, "title": scene.title, "start": scene.key == game.start }))
                    .collect()
            })
            .unwrap_or_default();
        let packages: Vec<serde_json::Value> = lock
            .as_ref()
            .map(|lock| {
                lock.packages
                    .iter()
                    .map(|package| {
                        serde_json::json!({
                            "name": package.name.to_string(),
                            "version": package.version.to_string(),
                            "direct": direct.contains_key(&package.name),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let roles: Vec<serde_json::Value> = builds
            .iter()
            .map(|build| serde_json::json!({
                "role": build.role.id(),
                "built": build.built.map(|(time, _)| time.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)),
                "bytes": build.built.map(|(_, bytes)| bytes),
            }))
            .collect();
        outln!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": name,
                "root": root,
                "projectId": manifest["projectId"],
                "app": manifest["app"],
                "language": runtime.language.id(),
                "preset": runtime.preset.id(),
                "sdk": runtime.sdk,
                "modules": receipt.as_ref().map(|receipt| receipt.modules.iter().map(|module| module.id()).collect::<Vec<_>>()),
                "digest": receipt.as_ref().map(|receipt| receipt.digest.clone()),
                "scenes": scenes,
                "packages": packages,
                "shaders": runtime.shaders,
                "roles": roles,
                "sessions": sessions.iter().map(|session| serde_json::json!({ "pid": session.pid, "role": session.role, "place": session.place })).collect::<Vec<_>>(),
            }))?
        );
        return Ok(());
    }

    let width = ui::ui().page_width();
    let g = widgets::glyphs();
    let mut notes = vec![
        if rust {
            "Rust".to_owned()
        } else {
            "Astra".to_owned()
        },
        runtime.preset.id().to_owned(),
    ];
    if let Some(branch) = git_branch(&dir) {
        notes.push(format!("git {branch}"));
    }
    outln!("{}", widgets::header(&name, &notes));
    if let Some(about) = game
        .as_ref()
        .map(|game| game.description.trim())
        .filter(|about| !about.is_empty())
    {
        outln!("  {}", style::muted(about));
    }

    let mut section = 0;
    let mut next_section = |title: &str| {
        section += 1;
        ui::out_lines(widgets::section(Some(section), title, width));
    };

    next_section("Game");
    let mut rows: Vec<(&str, String)> = vec![(
        "folder",
        style::path(project::shown_full(&root)).to_string(),
    )];
    if let Some(id) = manifest["app"]["id"].as_str() {
        rows.push(("app id", style::value(id).to_string()));
    }
    if let Some(id) = manifest["projectId"].as_str() {
        rows.push(("project id", style::faint(id).to_string()));
    }
    let engine = asterune_build::runtime::sdk();
    rows.push((
        "sdk",
        if runtime.sdk == engine || runtime.sdk.is_empty() {
            style::value(engine).to_string()
        } else {
            format!(
                "{}  {}",
                style::warn(&runtime.sdk),
                style::faint(format!("(this asterune is {engine})"))
            )
        },
    ));
    ui::out_lines(widgets::key_values(&rows));

    next_section("Build");
    let mut rows: Vec<(&str, String)> = vec![
        ("language", style::name(runtime.language.id()).to_string()),
        ("preset", style::name(runtime.preset.id()).to_string()),
    ];
    if let Some(receipt) = &receipt {
        let optional: Vec<&Module> = receipt
            .modules
            .iter()
            .filter(|module| module.group() != Group::Core)
            .collect();
        let ids = optional
            .iter()
            .map(|module| module.id())
            .collect::<Vec<_>>()
            .join(" ");
        let room = ui::ui().page_width().saturating_sub(16);
        let mut value = style::value(optional.len()).to_string();
        for line in text::wrap(&ids, room) {
            value.push('\n');
            value.push_str(&style::faint(line).to_string());
        }
        rows.push(("modules", value));
        rows.push(("digest", style::faint(&receipt.digest).to_string()));
    } else {
        rows.push((
            "modules",
            style::error("the composition cannot be built").to_string(),
        ));
    }
    ui::out_lines(widgets::key_values(&rows));
    if rust {
        outln!();
        let mut table =
            Table::new(&["role", "last dev build", "size"]).align(2, widgets::Align::Right);
        for build in &builds {
            let (when, size) = match build.built {
                Some((time, bytes)) => (
                    style::muted(text::ago(time)).to_string(),
                    style::faint(text::bytes(bytes)).to_string(),
                ),
                None => (style::faint("not built").to_string(), String::new()),
            };
            table.row(vec![style::name(build.role.id()).to_string(), when, size]);
        }
        ui::out_lines(table.render(ui::ui().out_width()));
    }

    if let Some(game) = &game {
        next_section("Scenes");
        let mut table = Table::new(&["", "scene", "title"]).flex(2);
        for scene in &game.scenes {
            let start = scene.key == game.start;
            table.row(vec![
                if start {
                    style::accent(g.play).to_string()
                } else {
                    " ".to_owned()
                },
                if start {
                    style::strong(&scene.key).to_string()
                } else {
                    scene.key.clone()
                },
                style::muted(&scene.title).to_string(),
            ]);
        }
        ui::out_lines(table.render(ui::ui().out_width()));
    }

    next_section("Packages");
    match &lock {
        Some(lock) if !lock.packages.is_empty() => {
            let mut table = Table::new(&["package", "version", "from"]).flex(2);
            for package in lock
                .packages
                .iter()
                .filter(|package| direct.contains_key(&package.name))
            {
                table.row(vec![
                    style::name(package.name.to_string()).to_string(),
                    style::value(package.version.to_string()).to_string(),
                    style::faint(package.source.to_string()).to_string(),
                ]);
            }
            ui::out_lines(table.render(ui::ui().out_width()));
            let indirect = lock.packages.len()
                - lock
                    .packages
                    .iter()
                    .filter(|package| direct.contains_key(&package.name))
                    .count();
            if indirect > 0 {
                outln!(
                    "  {}",
                    style::faint(format!(
                        "and {} they use",
                        text::count(indirect, "package", "packages")
                    ))
                );
            }
        }
        _ => outln!(
            "  {}",
            style::faint("none (asterune package add @asterune/hud adds one)")
        ),
    }

    if !runtime.shaders.is_empty() {
        next_section("Shader overrides");
        for (id, file) in &runtime.shaders {
            outln!(
                "  {}  {} {}",
                style::name(id),
                style::faint(g.arrow),
                style::path(file)
            );
        }
    }

    next_section("Running now");
    if sessions.is_empty() {
        outln!("  {}", style::faint("no session of this game"));
    } else {
        let mut table = Table::new(&["pid", "role", "place"]);
        for session in &sessions {
            table.row(vec![
                style::value(session.pid).to_string(),
                style::name(&session.role).to_string(),
                session.place.clone(),
            ]);
        }
        ui::out_lines(table.render(ui::ui().out_width()));
    }
    Ok(())
}

pub fn home() -> Result<()> {
    let dir = project::find_root();
    if project::is_project(&dir) {
        let matches = Matches::default();
        info(&matches)?;
        let width = ui::ui().page_width();
        ui::out_lines(widgets::section(None, "Commands", width));
        let rust = project::is_rust_game(&dir);
        let mut rows = if rust {
            vec![
                (
                    "asterune run --watch",
                    "play it; every save rebuilds and restarts it",
                ),
                ("asterune test", "its tests, in every role"),
            ]
        } else {
            vec![("asterune run", "play it")]
        };
        rows.extend([
            (
                "asterune check",
                if rust {
                    "its files, then every role's build"
                } else {
                    "its files: scenes, references and blobs"
                },
            ),
            ("asterune config", "its settings"),
            ("asterune help", "every command"),
        ]);
        ui::out_lines(widgets::commands(&rows));
        return Ok(());
    }
    help::print_top();
    let width = ui::ui().page_width();
    ui::out_lines(widgets::section(None, "Start", width));
    ui::out_lines(widgets::commands(&[
        (
            "asterune new",
            "make a game: it asks for its name, language and template",
        ),
        ("asterune doctor", "check this machine can build and export"),
    ]));
    Ok(())
}
