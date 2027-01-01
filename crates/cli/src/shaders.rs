use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use asterune_build::Runtime;
use asterune_shaders::project::{self, Standing};

use crate::args::Matches;
use crate::project::manifest;
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, text};
use crate::{outln, say};

pub fn run(m: &Matches) -> Result<()> {
    let dir = m.project_dir(false);
    let json = m.has("json");
    match (m.sub(), m.positionals.as_slice()) {
        ("list", []) => list(&dir, json),
        ("override", [id]) => add(&dir, id),
        ("remove", [id]) => remove(&dir, id),
        ("status", []) => status(&dir),
        ("diff", [id]) => diff(&dir, id),
        ("rebase", [id]) => rebase(&dir, id),
        (sub, _) => unreachable!("the table gives shaders {sub} no such arguments"),
    }
}

fn save(path: &Path, mut json: serde_json::Value, runtime: &Runtime) -> Result<()> {
    let problems: Vec<String> = runtime.problems().iter().map(ToString::to_string).collect();
    if !problems.is_empty() {
        bail!("the composition cannot be built: {}", problems.join("; "));
    }
    json["runtime"] = serde_json::to_value(runtime)?;
    std::fs::write(
        path,
        asterune_game_core::layout::manifest::manifest_text(&json),
    )
    .with_context(|| path.display().to_string())
}

fn list(dir: &Path, json: bool) -> Result<()> {
    let overridden = manifest(dir)
        .map(|(_, _, runtime)| runtime.shaders)
        .unwrap_or_default();
    let rows: Vec<(String, usize, Option<&String>)> = asterune_shaders::builtins()
        .iter()
        .map(|(id, source)| {
            let id = project::full(id);
            let file = overridden.get(&id);
            (id, source.lines().count(), file)
        })
        .collect();
    if json {
        let rows: Vec<serde_json::Value> = rows
            .iter()
            .map(|(id, lines, file)| serde_json::json!({ "id": id, "lines": lines, "override": file }))
            .collect();
        outln!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    let overrides = rows.iter().filter(|(_, _, file)| file.is_some()).count();
    say!(
        "{}",
        widgets::header(
            "Built-in shaders",
            &[
                text::count(rows.len(), "shader", "shaders"),
                format!("{overrides} overridden"),
            ]
        )
    );
    say!();
    let mut table =
        widgets::Table::new(&["id", "lines", "override"]).align(1, widgets::Align::Right);
    for (id, lines, file) in rows {
        let (id, file) = match file {
            Some(file) => (
                style::name(&id).to_string(),
                format!(
                    "{} {}",
                    style::faint(widgets::glyphs().arrow),
                    style::path(file)
                ),
            ),
            None => (id, String::new()),
        };
        table.row(vec![id, style::faint(lines).to_string(), file]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    Ok(())
}

fn add(dir: &Path, id: &str) -> Result<()> {
    let (path, json, mut runtime) = manifest(dir)?;
    let id = project::full(id);
    if let Some(file) = runtime.shaders.get(&id) {
        bail!("{id} is already overridden by {file}");
    }
    let file = project::create_override(dir, &id, &runtime.sdk)?;
    runtime.shaders.insert(id.clone(), file.clone());
    save(&path, json, &runtime)?;
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "{} {} {}  {}",
                style::name(&id),
                style::faint(widgets::glyphs().arrow),
                style::path(&file),
                style::faint("edit it; the engine uses it in place of the built-in")
            )
        )
    );
    Ok(())
}

fn remove(dir: &Path, id: &str) -> Result<()> {
    let (path, json, mut runtime) = manifest(dir)?;
    let id = project::full(id);
    let Some(file) = runtime.shaders.remove(&id) else {
        bail!("{id} is not overridden");
    };
    project::forget_base(dir, &id)?;
    save(&path, json, &runtime)?;
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "{} is the built-in again  {}",
                style::name(&id),
                style::faint(format!("{file} was kept on disk"))
            )
        )
    );
    Ok(())
}

fn status(dir: &Path) -> Result<()> {
    let (_, _, runtime) = manifest(dir)?;
    if runtime.shaders.is_empty() {
        say!(
            "{}",
            widgets::status(Status::Info, "the project overrides no built-in shader")
        );
        say!(
            "{}",
            widgets::hint("asterune shaders override post/tonemap copies one in")
        );
        return Ok(());
    }
    let mut changed = false;
    let mut table = widgets::Table::new(&["", "override", "file", "standing"]).flex(3);
    for (id, file) in &runtime.shaders {
        let (status, line) = match project::standing(dir, id, file)? {
            Standing::Current => (Status::Ok, style::muted("current").to_string()),
            Standing::UpstreamChanged { base, .. } => {
                changed = true;
                (
                    Status::Warn,
                    style::warn(format!(
                        "the engine changed it since SDK {} (asterune shaders diff {id})",
                        base.sdk
                    ))
                    .to_string(),
                )
            }
            Standing::Unrecorded => (
                Status::Info,
                style::faint("no base recorded (written by hand)").to_string(),
            ),
            Standing::Gone => (
                Status::Fail,
                style::error("this engine has no such built-in").to_string(),
            ),
        };
        table.row(vec![
            widgets::status_glyph(status),
            style::name(id).to_string(),
            style::path(file).to_string(),
            line,
        ]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    if changed {
        say!(
            "{}",
            widgets::hint("resolve each, then asterune shaders rebase <id>")
        );
    }
    Ok(())
}

fn diff(dir: &Path, id: &str) -> Result<()> {
    let (_, _, runtime) = manifest(dir)?;
    let id = project::full(id);
    let file = runtime
        .shaders
        .get(&id)
        .ok_or_else(|| anyhow!("{id} is not overridden"))?;
    match project::standing(dir, &id, file)? {
        Standing::UpstreamChanged {
            base_text: Some(base),
            upstream,
            ours,
            ..
        } => print_diff(&project::three_way(&base, &upstream, &ours)),
        Standing::UpstreamChanged { upstream, ours, .. } => print_diff(&format!(
            "--- this SDK's built-in → the project's file (the base copy is missing)\n{}",
            project::diff(&upstream, &ours, 2)
        )),
        Standing::Current => say!(
            "{}",
            widgets::status(
                Status::Ok,
                &format!("{id}: built-in shader is unchanged since override")
            )
        ),
        Standing::Unrecorded => {
            let upstream = asterune_shaders::builtin(&id).unwrap_or_default();
            let ours = std::fs::read_to_string(dir.join(file))?;
            print_diff(&format!(
                "--- this SDK's built-in → the project's file\n{}",
                project::diff(upstream, &ours, 2)
            ));
        }
        Standing::Gone => say!(
            "{}",
            widgets::status(
                Status::Fail,
                &format!("{id}: this engine has no such built-in")
            )
        ),
    }
    Ok(())
}

fn rebase(dir: &Path, id: &str) -> Result<()> {
    let (_, _, runtime) = manifest(dir)?;
    let id = project::full(id);
    if !runtime.shaders.contains_key(&id) {
        bail!("{id} is not overridden");
    }
    project::rebase(dir, &id, &runtime.sdk)?;
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!("{}: its base is this SDK's built-in", style::name(&id))
        )
    );
    Ok(())
}

fn print_diff(diff: &str) {
    for line in diff.lines() {
        outln!("{}", widgets::diff_line(line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_creation_mapping_and_removal() {
        let dir = asterune_testkit::scratch_path("cli-shaders");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Runtime::astra(asterune_build::Preset::Full);
        std::fs::write(
            dir.join("asterune.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "format": 1,
                "projectId": "shaders",
                "name": "Shaders",
                "app": { "id": "com.example.shaders" },
                "runtime": runtime,
            }))
            .unwrap(),
        )
        .unwrap();
        add(&dir, "post/tonemap").unwrap();
        let (_, _, runtime) = manifest(&dir).unwrap();
        assert_eq!(
            runtime
                .shaders
                .get("builtin://post/tonemap")
                .map(String::as_str),
            Some("shaders/post/tonemap.wgsl")
        );
        assert!(dir.join("shaders/post/tonemap.wgsl").is_file());
        assert!(
            add(&dir, "builtin://post/tonemap").is_err(),
            "already overridden"
        );
        remove(&dir, "post/tonemap").unwrap();
        let (_, _, runtime) = manifest(&dir).unwrap();
        assert!(runtime.shaders.is_empty());
        assert!(
            dir.join("shaders/post/tonemap.wgsl").is_file(),
            "the file stays"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
