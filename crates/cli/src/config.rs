use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use asterune_build::Runtime;
use asterune_game_core::layout::MANIFEST_FILE;
use asterune_game_core::live_settings::{self, Command};
use asterune_game_core::project_settings::{self, SCHEMA, SettingsLayers};
use asterune_game_core::reflection::Variant;
use asterune_game_core::settings;

use crate::args::{Matches, UsageError, usage_error};
use crate::project;
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, text};
use crate::{errln, outln, say};

const COMPOSITION: &[(&str, &str)] = &[
    (
        "runtime.language",
        "the language of the game's code: rust or astra",
    ),
    (
        "runtime.preset",
        "the modules it starts from: headless, basic-3d, standard-3d or full",
    ),
];

pub fn run(m: &Matches) -> Result<()> {
    let dir = m.project_dir(false);
    let platform = m.value("platform");
    let session = m
        .value("session")
        .map(|pid| {
            pid.parse::<u32>()
                .map_err(|_| usage_error(&m.path, "--session needs a running session's process ID"))
        })
        .transpose()?;
    let live = m.has("live") || session.is_some();
    let positional = m.positionals.as_slice();
    if live {
        return match (m.sub(), positional) {
            ("get", [id]) => live_command(&dir, session, Command::Get { id: id.clone() }),
            ("set", [id, value]) => live_command(
                &dir,
                session,
                Command::Set {
                    id: id.clone(),
                    value: value.clone(),
                },
            ),
            ("sessions", []) => list_sessions(&dir),
            _ => Err(usage_error(
                &m.path,
                "--live takes get <id>, set <id> <value> or sessions",
            )
            .into()),
        };
    }
    match (m.sub(), positional) {
        ("list", []) => {
            let category = m.value("category");
            if let Some(category) = category {
                check_category(&m.path, category)?;
            }
            list(&dir, category)
        }
        ("sessions", []) => list_sessions(&dir),
        ("get", [id]) => get(&dir, platform, id),
        ("set", [id, value]) => set(&dir, platform, id, value),
        (sub, _) => unreachable!("the table gives config {sub} no such arguments"),
    }
}

fn check_category(path: &[&'static str], category: &str) -> Result<(), UsageError> {
    let names = std::iter::once("runtime").chain(SCHEMA.iter().map(|spec| spec.category));
    if names
        .clone()
        .any(|name| name.eq_ignore_ascii_case(category))
    {
        return Ok(());
    }
    Err(
        usage_error(path, format!("no category is named {category:?}"))
            .suggest(category, names, |near| format!("did you mean {near}?"))
            .or_hint("asterune config list shows them"),
    )
}

fn composition_value(runtime: &Runtime, id: &str) -> Option<String> {
    let json = serde_json::to_value(runtime).ok()?;
    let key = id.strip_prefix("runtime.")?;
    json.get(key).map(|value| match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}

fn kind_badge(kind: &str) -> String {
    let tone = match kind {
        "rebuild" => style::EMBER,
        "live" => style::OK,
        "player's" => style::TEXT_3,
        _ => style::TEXT_2,
    };
    widgets::badge(kind, tone)
}

fn list(dir: &Path, category: Option<&str>) -> Result<()> {
    let composition = project::runtime_of(dir).ok();
    let (layers, problems) = SettingsLayers::read_project(dir);
    let values = layers.resolve(project_settings::Platform::Desktop);
    let wanted = |name: &str| category.is_none_or(|category| category.eq_ignore_ascii_case(name));
    say!(
        "{}",
        widgets::header(
            &format!("Settings of {}", project::name(dir)),
            &[
                "desktop".to_owned(),
                project::shown(&dir.join(project_settings::SETTINGS_FILE))
            ]
        )
    );
    for problem in &problems {
        errln!(
            "{}",
            widgets::status(Status::Warn, &format!("{} {}", problem.at, problem.reason))
        );
    }
    let width = ui::ui().out_width();
    let mut sections: Vec<(&str, Vec<Vec<String>>)> = Vec::new();
    let mut kinds: Vec<&str> = Vec::new();
    if wanted("runtime") {
        kinds.push("rebuild");
        let rows = COMPOSITION
            .iter()
            .map(|(id, docs)| {
                let value = composition
                    .as_ref()
                    .and_then(|runtime| composition_value(runtime, id))
                    .unwrap_or_else(|| "-".into());
                vec![
                    style::name(id).to_string(),
                    style::value(value).to_string(),
                    kind_badge("rebuild"),
                    style::muted(docs).to_string(),
                ]
            })
            .collect();
        sections.push(("Composition", rows));
    }
    for (index, spec) in SCHEMA.iter().enumerate() {
        if !wanted(spec.category) {
            continue;
        }
        let kind = match (spec.user, spec.live) {
            (true, _) => "player's",
            (false, true) => "live",
            (false, false) => "at start",
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
        let row = vec![
            if spec.user {
                style::faint(spec.id).to_string()
            } else {
                style::name(spec.id).to_string()
            },
            style::value(settings::shown(values.value(index)).replace('\n', ", ")).to_string(),
            kind_badge(kind),
            style::muted(spec.docs).to_string(),
        ];
        match sections
            .iter_mut()
            .find(|(title, _)| *title == spec.category)
        {
            Some((_, rows)) => rows.push(row),
            None => sections.push((spec.category, vec![row])),
        }
    }
    let rule_width = ui::ui().page_width();
    let all: Vec<Vec<String>> = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().cloned())
        .collect();
    let mut widths = widgets::Table::widths_of(&all);
    widths.truncate(3);
    for (number, (title, rows)) in sections.into_iter().enumerate() {
        ui::out_lines(widgets::section(Some(number + 1), title, rule_width));
        let mut table = widgets::Table::new(&["", "", "", ""])
            .flex(3)
            .min_widths(widths.clone());
        for row in rows {
            table.row(row);
        }
        ui::out_lines(table.render(width));
    }
    say!();
    let room = ui::ui().err_width().min(widgets::RULE_END);
    let mut line = String::new();
    for (kind, means) in [
        ("rebuild", "applies on next build"),
        ("at start", "applies on launch"),
        ("live", "changes in a running game too (--live)"),
        ("player's", "the player sets it"),
    ] {
        if !kinds.contains(&kind) {
            continue;
        }
        let key = format!("  {} {}", kind_badge(kind), style::faint(means));
        if !line.is_empty() && text::width(&line) + text::width(&key) > room {
            say!("{line}");
            line.clear();
        }
        line.push_str(&key);
    }
    say!("{line}");
    Ok(())
}

fn get(dir: &Path, platform: Option<&str>, id: &str) -> Result<()> {
    if COMPOSITION.iter().any(|(known, _)| *known == id) {
        let (path, _, runtime) = project::manifest(dir)?;
        let value = composition_value(&runtime, id).unwrap_or_default();
        outln!("{value}");
        say!("  {}", style::faint(format!("from {}", path.display())));
        return Ok(());
    }
    let (value, path) = project_setting(dir, platform, id, None)?;
    outln!("{}", settings::shown(&value));
    say!(
        "  {}",
        style::faint(format!(
            "from {}{}",
            path.display(),
            platform.map_or(String::new(), |platform| format!(", {platform}"))
        ))
    );
    Ok(())
}

fn set(dir: &Path, platform: Option<&str>, id: &str, value: &str) -> Result<()> {
    if !COMPOSITION.iter().any(|(known, _)| *known == id) {
        let (value, path) = project_setting(dir, platform, id, Some(value))?;
        say!(
            "{}",
            widgets::status(
                Status::Ok,
                &format!(
                    "{} = {}  {}",
                    style::name(id),
                    style::value(settings::shown(&value).replace('\n', ", ")),
                    style::faint(format!(
                        "in {}{}; applies on next launch (or immediately with --live)",
                        path.display(),
                        platform.map_or(String::new(), |platform| format!(" ({platform})"))
                    ))
                )
            )
        );
        return Ok(());
    }
    let mut json = project::manifest_json(dir)?;
    let path = dir.join(MANIFEST_FILE);
    let key = id.trim_start_matches("runtime.");
    json["runtime"][key] = serde_json::Value::String(value.to_owned());
    let runtime = project::runtime_in(&path, &json)
        .map_err(|error| anyhow!("{id} = {value:?}: {error:#}"))?;
    let problems = runtime.problems();
    if !problems.is_empty() {
        let problems: Vec<String> = problems.iter().map(ToString::to_string).collect();
        bail!("{id} = {value:?} cannot be built: {}", problems.join("; "));
    }
    let text = asterune_game_core::layout::manifest::manifest_text(&json);
    std::fs::write(&path, text).with_context(|| path.display().to_string())?;
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "{} = {}  {}",
                style::name(id),
                style::value(value),
                style::faint(format!("in {}; applies on next build", path.display()))
            )
        )
    );
    Ok(())
}

fn project_setting(
    dir: &Path,
    platform: Option<&str>,
    id: &str,
    value: Option<&str>,
) -> Result<(Variant, PathBuf)> {
    let (_, spec) = project(id)?;
    let path = dir.join(project_settings::SETTINGS_FILE);
    let (mut layers, problems) = SettingsLayers::read_project(dir);
    if let Some(problem) = problems.first() {
        bail!("{}: {} {}", path.display(), problem.at, problem.reason);
    }
    let resolved_platform = match platform {
        None | Some("desktop") => project_settings::Platform::Desktop,
        Some("mobile") => project_settings::Platform::Mobile,
        Some("vr") => project_settings::Platform::Vr,
        Some("server") => project_settings::Platform::Server,
        Some(other) => bail!("{other} is not a platform: desktop, mobile, vr or server"),
    };
    let (index, _) = project_settings::find(id).expect("found above");
    let current = layers.resolve(resolved_platform).value(index).clone();
    let Some(text) = value else {
        return Ok((current, path));
    };
    let parsed = if matches!(spec.kind, project_settings::SettingKind::Names) {
        Variant::String(
            text.split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    } else {
        settings::parse_text(text, &current)
            .ok_or_else(|| anyhow!("{id} is a {} and does not take {text:?}", spec.astra_type()))?
    };
    let accepted = spec
        .accept(&parsed)
        .ok_or_else(|| anyhow!("{id} is a {} and does not take {text:?}", spec.astra_type()))?;
    match platform {
        Some(name) => {
            layers
                .platforms
                .entry(name.to_owned())
                .or_default()
                .insert(spec.id, accepted.clone());
        }
        None => {
            layers.project.insert(spec.id, accepted.clone());
        }
    }
    layers
        .write_project(dir)
        .with_context(|| path.display().to_string())?;
    Ok((accepted, path))
}

fn project(id: &str) -> Result<(usize, &'static project_settings::SettingSpec)> {
    let Some((index, spec)) = project_settings::find(id) else {
        bail!("no setting is named {id} (asterune config list shows them)");
    };
    if spec.user {
        bail!(
            "{} is a per-player setting ({}), stored on the player's device and read via \
             Settings.{}.{}",
            spec.id,
            spec.astra_type(),
            spec.category,
            spec.name
        );
    }
    Ok((index, spec))
}

fn list_sessions(dir: &Path) -> Result<()> {
    let sessions = project::sessions(dir);
    if sessions.is_empty() {
        say!(
            "{}",
            widgets::status(Status::Info, "no session of this project is running")
        );
        say!("{}", widgets::hint("asterune run starts one"));
        return Ok(());
    }
    let mut table = widgets::Table::new(&["pid", "role", "place"]).align(0, widgets::Align::Right);
    for session in sessions {
        table.row(vec![
            style::value(session.pid).to_string(),
            style::name(&session.role).to_string(),
            if session.place.is_empty() {
                "-".to_owned()
            } else {
                session.place.clone()
            },
        ]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    Ok(())
}

fn live_command(dir: &Path, session: Option<u32>, command: Command) -> Result<()> {
    let id = match &command {
        Command::Get { id } | Command::Set { id, .. } => id.clone(),
    };
    if id.starts_with("runtime.") {
        bail!(
            "{id} is part of the build: it changes in asterune.json (without --live) and takes effect at the next build"
        );
    }
    let pid = match session {
        Some(pid) => pid,
        None => {
            let sessions = project::sessions(dir);
            match sessions.as_slice() {
                [] => bail!(
                    "no session of this project is running (start one with asterune run, or Studio's Play)"
                ),
                [only] => only.pid,
                several => bail!(
                    "{} sessions of this project are running; name one with --session <pid>:\n{}",
                    several.len(),
                    several
                        .iter()
                        .map(|session| format!(
                            "  {}  {} {}",
                            session.pid, session.role, session.place
                        ))
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
            }
        }
    };
    let reply = live_settings::send(pid, &command, std::time::Duration::from_secs(5))
        .map_err(|error| anyhow!(error))?;
    if let Some(error) = reply.error {
        bail!("{error}");
    }
    let value = reply.value.unwrap_or_default();
    if matches!(command, Command::Get { .. }) {
        outln!("{value}");
        say!("  {}", style::faint(format!("live, session {pid}")));
        return Ok(());
    }
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "{} = {}  {}",
                style::name(&id),
                style::value(value),
                widgets::badge(&format!("live, session {pid}"), style::OK)
            )
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_setting_is_edited_and_checked_in_manifest() {
        let dir = asterune_testkit::scratch_path("config");
        std::fs::create_dir_all(&dir).unwrap();
        let mut runtime =
            serde_json::to_value(Runtime::rust(asterune_build::Preset::Full, "game")).unwrap();
        runtime["format"] = 1.into();
        std::fs::write(
            dir.join("asterune.json"),
            serde_json::json!({ "format": 1, "projectId": "p", "name": "Game", "runtime": runtime }).to_string(),
        )
        .unwrap();
        set(&dir, None, "runtime.preset", "headless").unwrap();
        let json = project::manifest_json(&dir).unwrap();
        assert_eq!(json["runtime"]["preset"], "headless");
        assert_eq!(json["name"], "Game", "the rest of the manifest stays");
        assert!(
            set(&dir, None, "runtime.preset", "giant").is_err(),
            "not a preset"
        );
        assert!(project("Physics.Gravity").is_ok());
        assert!(project("Audio.Volume").is_err(), "the player's own");
        assert!(project("nothing.here").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn project_settings_are_edited_in_settings_file() {
        let project = asterune_testkit::scratch_path("config-settings");
        asterune_game_core::layout::manifest::create_project(
            &project,
            "Settings",
            serde_json::to_value(Runtime::astra(asterune_build::Preset::Full)).unwrap(),
            serde_json::json!({}),
            "main",
            "Main",
        )
        .unwrap();
        set(&project, None, "physics.gravity", "12").unwrap();
        set(&project, Some("mobile"), "Physics.Gravity", "6").unwrap();
        let text = std::fs::read_to_string(project.join("settings.json")).unwrap();
        assert!(text.contains("\"Gravity\": 12"), "{text}");
        assert!(text.contains("\"mobile\""), "{text}");
        let (value, _) = project_setting(&project, None, "Physics.Gravity", None).unwrap();
        assert_eq!(value, Variant::Float(12.0));
        let (value, _) =
            project_setting(&project, Some("mobile"), "Physics.Gravity", None).unwrap();
        assert_eq!(value, Variant::Float(6.0));
        assert!(set(&project, None, "Physics.Gravity", "dusk").is_err());
        assert!(set(&project, Some("toaster"), "Physics.Gravity", "3").is_err());
        set(
            &project,
            None,
            "Physics.CollisionGroups",
            "Players, Bullets",
        )
        .unwrap();
        let text = std::fs::read_to_string(project.join("settings.json")).unwrap();
        assert!(text.contains("\"Bullets\""), "{text}");
        assert!(get(&project, None, "Audio.Volume").is_err());
        std::fs::remove_dir_all(&project).unwrap();
    }
}
