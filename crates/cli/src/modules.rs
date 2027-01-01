use std::path::Path;

use anyhow::{Context, Result, anyhow};
use asterune_build::{Group, Module, Runtime, Target};

use crate::args::{Matches, UsageError, usage_error};
use crate::project::manifest;
use crate::ui;
use crate::ui::style;
use crate::ui::widgets::{self, Node, Status};
use crate::{outln, say};

pub fn run(m: &Matches) -> Result<()> {
    let dir = m.project_dir(false);
    let target = match m.value("target") {
        None => None,
        Some(id) => Some(Target::parse(id).ok_or_else(|| {
            usage_error(
                &m.path,
                format!(
                    "unknown target {id:?}; one of {}",
                    Target::ALL
                        .iter()
                        .map(|target| target.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })?),
    };
    let json = m.has("json");
    match (m.sub(), m.positionals.as_slice()) {
        ("list", []) => list(&dir, target, json),
        ("explain", [module]) => explain(&dir, &module_id(&m.path, module)?, target),
        ("add", [module]) => edit(&dir, module_id(&m.path, module)?, true),
        ("remove", [module]) => edit(&dir, module_id(&m.path, module)?, false),
        ("template", [preset]) => template(preset, json),
        (sub, _) => unreachable!("the table gives modules {sub} no such arguments"),
    }
}

fn module_id(path: &[&'static str], id: &str) -> Result<Module, UsageError> {
    Module::parse(id).ok_or_else(|| {
        usage_error(path, format!("no module is named {id:?}"))
            .suggest(id, Module::ALL.iter().map(|module| module.id()), |near| {
                format!("did you mean {near}?")
            })
            .or_hint("asterune modules list shows them")
    })
}

fn problems(runtime: &Runtime) -> anyhow::Error {
    let problems: Vec<String> = runtime.problems().iter().map(ToString::to_string).collect();
    anyhow!("the composition cannot be built: {}", problems.join("; "))
}

fn list(dir: &Path, target: Option<Target>, json: bool) -> Result<()> {
    let (_, _, runtime) = manifest(dir)?;
    let receipt = runtime.receipt(target).map_err(|_| problems(&runtime))?;
    if json {
        outln!("{}", serde_json::to_string_pretty(&receipt)?);
        return Ok(());
    }
    let mut notes = vec![
        format!("{} game", runtime.language.id()),
        format!("preset {}", receipt.preset),
    ];
    if let Some(target) = target {
        notes.push(format!("target {}", target.id()));
    }
    say!("{}", widgets::header("Modules", &notes));
    let g = widgets::glyphs();
    let width = ui::ui().out_width();
    let groups = [
        (Group::Simulation, "Simulation"),
        (Group::Presentation, "Presentation"),
        (Group::Other, "Other"),
    ];
    let id_width = Module::ALL
        .iter()
        .filter(|module| module.group() != Group::Core)
        .map(|module| module.id().len())
        .max()
        .unwrap_or(0);
    for (number, (group, title)) in groups.iter().enumerate() {
        let modules: Vec<&Module> = Module::ALL
            .iter()
            .filter(|module| module.group() == *group)
            .collect();
        if modules.is_empty() {
            continue;
        }
        ui::out_lines(widgets::section(
            Some(number + 1),
            title,
            ui::ui().page_width(),
        ));
        let mut table = widgets::Table::new(&["", "", ""])
            .flex(2)
            .min_widths(vec![0, id_width]);
        for module in modules {
            let on = receipt.modules.contains(module);
            let from_preset = runtime.preset.members().contains(module);
            let edited =
                runtime.modules.add.contains(module) || runtime.modules.remove.contains(module);
            let mark = if on {
                style::ok(g.on).to_string()
            } else {
                style::faint(g.off).to_string()
            };
            let id = if on {
                style::name(module.id()).to_string()
            } else {
                style::faint(module.id()).to_string()
            };
            let mut summary = if on {
                module.summary().to_owned()
            } else {
                style::faint(module.summary()).to_string()
            };
            if edited {
                summary.push_str(&format!(
                    "  {}",
                    widgets::badge(if on { "added" } else { "removed" }, style::EMBER)
                ));
            } else if on && !from_preset {
                summary.push_str(&format!("  {}", widgets::badge("needed", style::TEXT_3)));
            }
            table.row(vec![mark, id, summary]);
        }
        ui::out_lines(table.render(width));
    }
    say!();
    say!(
        "  {} {}",
        style::faint("digest"),
        style::faint(&receipt.digest)
    );
    Ok(())
}

fn explain(dir: &Path, module: &Module, target: Option<Target>) -> Result<()> {
    let (_, _, runtime) = manifest(dir)?;
    let g = widgets::glyphs();
    let mut children = Vec::new();
    let head = match runtime.explain(*module, target) {
        None => format!(
            "{}  {}",
            style::strong(module.id()),
            style::faint("is not in the build")
        ),
        Some(explanation) => {
            children.push(Node::leaf(format!(
                "{} {}",
                style::faint("why"),
                explanation.reason.describe()
            )));
            if !explanation.needed_by.is_empty() {
                children.push(Node::new(
                    style::faint("needed by").to_string(),
                    explanation
                        .needed_by
                        .iter()
                        .map(|module| Node::leaf(style::name(module.id()).to_string()))
                        .collect(),
                ));
            }
            format!(
                "{} {}  {}",
                style::ok(g.on),
                style::strong(module.id()),
                style::faint("is in the build")
            )
        }
    };
    let needs = module.needs();
    if !needs.is_empty() {
        children.push(Node::new(
            style::faint("needs").to_string(),
            needs
                .iter()
                .map(|need| Node::leaf(style::name(need.id()).to_string()))
                .collect(),
        ));
    }
    children.push(Node::leaf(style::muted(module.summary()).to_string()));
    ui::out_lines(widgets::tree(&Node::new(head, children)));
    Ok(())
}

fn template(preset: &str, json: bool) -> Result<()> {
    let preset = asterune_build::Preset::parse(preset)
        .filter(|preset| asterune_build::templates::PRESETS.contains(preset))
        .ok_or_else(|| {
            anyhow!(
                "no template is published for {preset:?}; one of {}",
                asterune_build::templates::PRESETS
                    .iter()
                    .map(|preset| preset.id())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    let modules = asterune_build::templates::modules(preset);
    let features = asterune_build::templates::features(&modules);
    if json {
        let ids: Vec<&str> = modules.iter().map(|module| module.id()).collect();
        outln!(
            "{}",
            serde_json::json!({ "preset": preset.id(), "modules": ids, "features": features })
        );
    } else {
        outln!("{}", features.join(","));
    }
    Ok(())
}

fn edit(dir: &Path, module: Module, add: bool) -> Result<()> {
    let (path, mut json, mut runtime) = manifest(dir)?;
    let (into, out) = if add {
        (&mut runtime.modules.add, &mut runtime.modules.remove)
    } else {
        (&mut runtime.modules.remove, &mut runtime.modules.add)
    };
    let undone = out.len();
    out.retain(|other| *other != module);
    let undone = out.len() != undone;
    let preset_has = runtime.preset.members().contains(&module);
    if !undone && add != preset_has && !into.contains(&module) {
        into.push(module);
        into.sort();
    }
    if !runtime.problems().is_empty() {
        return Err(problems(&runtime));
    }
    json["runtime"] = serde_json::to_value(&runtime)?;
    std::fs::write(
        &path,
        asterune_game_core::layout::manifest::manifest_text(&json),
    )
    .with_context(|| path.display().to_string())?;
    let receipt = runtime.receipt(None).map_err(|_| problems(&runtime))?;
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "{} {}  {}",
                style::name(module.id()),
                if receipt.modules.contains(&module) {
                    "is in the build"
                } else {
                    "is out of the build"
                },
                style::faint(format!("in {}; digest {}", path.display(), receipt.digest))
            )
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_are_added_removed_and_explained_in_manifest() {
        let dir = asterune_testkit::scratch_path("modules");
        std::fs::create_dir_all(&dir).unwrap();
        let mut runtime =
            serde_json::to_value(Runtime::rust(asterune_build::Preset::Basic3d, "game")).unwrap();
        runtime["format"] = 1.into();
        std::fs::write(
            dir.join("asterune.json"),
            serde_json::json!({ "format": 1, "projectId": "p", "name": "Game", "runtime": runtime }).to_string(),
        )
        .unwrap();
        edit(&dir, Module::RenderGi, true).unwrap();
        let (_, json, runtime) = manifest(&dir).unwrap();
        assert_eq!(json["name"], "Game", "the rest of the manifest stays");
        assert_eq!(runtime.modules.add, [Module::RenderGi]);
        assert!(
            runtime
                .receipt(None)
                .unwrap()
                .modules
                .contains(&Module::RenderShadows)
        );
        edit(&dir, Module::RenderGi, false).unwrap();
        let (_, _, runtime) = manifest(&dir).unwrap();
        assert!(
            runtime.modules.add.is_empty() && runtime.modules.remove.is_empty(),
            "undone"
        );
        edit(&dir, Module::Audio, false).unwrap();
        let (_, _, runtime) = manifest(&dir).unwrap();
        assert_eq!(
            runtime.modules.remove,
            [Module::Audio],
            "a preset member is removed"
        );
        let refused = edit(&dir, Module::Ui, false).unwrap_err().to_string();
        assert!(refused.contains("headless"), "{refused}");
        explain(&dir, &Module::Render, None).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
