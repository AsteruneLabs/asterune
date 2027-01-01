use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use asterune_build::native::{self, Sdk};
use asterune_build::{Preset, Runtime};
use asterune_game_core::layout;

use crate::args::{Matches, usage_error};
use crate::project::shown;
use crate::ui::progress::Progress;
use crate::ui::prompt::{self, Choice};
use crate::ui::widgets::{self, Status};
use crate::ui::{self, style, text};
use crate::{errln, outln, say};

pub fn template_about(id: &str) -> &'static str {
    match id {
        "baseplate" => {
            "Ground, a spawn, a fall that respawns, and the character with its third-person camera"
        }
        "first-person" => "The Baseplate with the camera held in first person (the cursor locks)",
        "vr" => "The Baseplate with @asterune/vr: moving, turning, comfort and hands in a headset",
        "empty" => "Nothing: Play spawns nothing",
        _ => "",
    }
}

fn slug(title: &str) -> String {
    title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

struct Plan {
    dir: PathBuf,
    title: String,
    template: &'static layout::templates::Template,
    astra: bool,
    split: bool,
}

fn find_template(id: &str, path: &[&'static str]) -> Result<&'static layout::templates::Template> {
    layout::templates::find(id).ok_or_else(|| {
        let names: Vec<&str> = layout::templates::TEMPLATES
            .iter()
            .map(|template| template.id)
            .collect();
        usage_error(
            path,
            format!("no template '{id}': there are {}", names.join(", ")),
        )
        .suggest(id, names.iter().copied(), |near| {
            format!("did you mean --template {near}?")
        })
        .into()
    })
}

fn ask(m: &Matches) -> Result<Plan> {
    say!(
        "{}",
        widgets::header("A new game", &["Esc cancels".to_owned()])
    );
    errln!();
    let title = match m.value("name") {
        Some(name) => name.to_owned(),
        None => prompt::input("Name", "My Game")?,
    };
    let default_dir = {
        let slug = slug(&title);
        if slug.is_empty() {
            "game".to_owned()
        } else {
            slug
        }
    };
    let dir = prompt::input("Folder", &format!("./{default_dir}"))?;
    let astra = if m.has("astra") || m.has("split") {
        m.has("astra")
    } else {
        let choice = prompt::select(
            "Language",
            &[
                Choice {
                    label: "Rust",
                    hint: "compiled gameplay: shared, client and server modules",
                },
                Choice {
                    label: "Astra",
                    hint: "scripts in Studio, no build",
                },
            ],
            0,
        )?;
        choice == 1
    };
    let template = match m.value("template") {
        Some(id) => find_template(id, &m.path)?,
        None => {
            let choices: Vec<Choice<'_>> = layout::templates::TEMPLATES
                .iter()
                .map(|template| Choice {
                    label: template.id,
                    hint: template_about(template.id),
                })
                .collect();
            let index = prompt::select("Template", &choices, 0)?;
            &layout::templates::TEMPLATES[index]
        }
    };
    let split = if astra || m.has("split") {
        m.has("split")
    } else {
        prompt::confirm("Shared, client and server as crates of their own?", false)?
    };
    errln!();
    Ok(Plan {
        dir: PathBuf::from(dir),
        title,
        template,
        astra,
        split,
    })
}

pub fn new(m: &Matches) -> Result<()> {
    let interactive = m.positional(0).is_none() && !m.has("yes") && prompt::available();
    let plan = if interactive {
        ask(m)?
    } else {
        let dir = m.positional(0).ok_or_else(|| {
            usage_error(&m.path, "asterune new needs a folder to make the game in")
                .hint("asterune new my-game (or run it at a terminal, and it asks)")
        })?;
        let dir = PathBuf::from(dir);
        let title = m.value("name").map(str::to_owned).unwrap_or_else(|| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Game".to_owned())
        });
        Plan {
            template: find_template(m.value("template").unwrap_or("baseplate"), &m.path)?,
            dir,
            title,
            astra: m.has("astra"),
            split: m.has("split"),
        }
    };
    if plan.split && plan.astra {
        return Err(usage_error(
            &m.path,
            "--split splits a Rust game's crates; an Astra game has none",
        )
        .into());
    }
    make(&plan)
}

fn make(plan: &Plan) -> Result<()> {
    let Plan {
        dir,
        title,
        template,
        astra,
        split,
    } = plan;
    let (astra, split) = (*astra, *split);
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        bail!("{} is not empty", dir.display());
    }
    let progress = Progress::start(format!("Making {title}"));
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let runtime = if astra {
        Runtime::astra(Preset::Full)
    } else {
        Runtime::rust(Preset::Full, "game")
    };
    let slug = slug(title);
    let app_id = format!(
        "game.{}.{:08x}",
        if slug.is_empty() { "game" } else { &slug },
        asterune_game_core::instance::fresh_unique_id() as u32
    );
    progress.set_detail("the project and its start scene");
    layout::manifest::create_project(
        dir,
        title,
        serde_json::to_value(&runtime)?,
        serde_json::json!({ "id": app_id, "displayName": title }),
        "main",
        "Main",
    )
    .map_err(|error| anyhow!("{error}"))?;
    template
        .apply(dir, "main")
        .map_err(|error| anyhow!("{error}"))?;
    if astra {
        layout::write_assets_module(dir, false).map_err(|error| anyhow!("{error}"))?;
    } else {
        progress.set_detail("the gameplay package and its Cargo workspace");
        let sdk = Sdk::locate()?;
        for (path, text) in native::scaffold("game", split) {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, text)?;
        }
        layout::write_assets_module(dir, true).map_err(|error| anyhow!("{error}"))?;
        let project = native::NativeProject::open(dir)?;
        native::set_up(&project, &sdk)?;
    }
    let took = progress.finish();
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "Made {}  {}",
                style::strong(title),
                style::faint(format!(
                    "{} {} {} template {} {}",
                    if astra { "Astra" } else { "Rust" },
                    widgets::glyphs().dot,
                    template.id,
                    widgets::glyphs().dot,
                    text::duration(took)
                ))
            )
        )
    );
    say!("    {}", style::path(shown(dir)));
    next_steps(dir, astra);
    Ok(())
}

fn next_steps(dir: &Path, astra: bool) {
    if ui::ui().quiet {
        return;
    }
    let width = ui::ui().err_width();
    ui::err_lines(widgets::section(None, "Next", width));
    let cd = format!("cd {}", shown(dir));
    let mut steps = vec![(cd.as_str(), "")];
    if astra {
        steps.push(("asterune run", "play it"));
    } else {
        steps.extend([
            (
                "asterune run --watch",
                "play it; every save rebuilds and restarts it",
            ),
            ("asterune test", "its tests, in every role"),
        ]);
    }
    steps.extend([
        ("asterune info", "see what is in it"),
        ("asterune init-git", "scene files that merge per instance"),
    ]);
    ui::err_lines(widgets::commands(&steps));
}

pub fn templates(m: &Matches) -> Result<()> {
    if m.has("json") {
        let rows: Vec<serde_json::Value> = layout::templates::TEMPLATES
            .iter()
            .map(|template| serde_json::json!({ "id": template.id, "about": template_about(template.id) }))
            .collect();
        outln!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    say!(
        "{}",
        widgets::header("Templates", &["each in Rust or Astra".to_owned()])
    );
    say!();
    let mut table = widgets::Table::new(&["template", "what it starts with"]).flex(1);
    for (index, template) in layout::templates::TEMPLATES.iter().enumerate() {
        let id = if index == 0 {
            format!("{} {}", style::name(template.id), style::faint("(default)"))
        } else {
            style::name(template.id).to_string()
        };
        table.row(vec![id, template_about(template.id).to_owned()]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    say!();
    say!(
        "  {} {}",
        style::faint("Make one:"),
        style::command("asterune new my-game --template first-person")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_titles_generate_slugs() {
        for template in layout::templates::TEMPLATES {
            assert!(!template_about(template.id).is_empty(), "{}", template.id);
        }
        assert_eq!(slug("My Tycoon 2!"), "my-tycoon-2");
        assert_eq!(slug("!!!"), "");
    }
}
