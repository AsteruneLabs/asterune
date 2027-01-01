use std::ffi::OsString;

use crate::StudioProject;
use anyhow::{Result, anyhow, bail};
use asterune_game_core::instance::object::Recipe;
use asterune_studio_document::construction::creatable_classes;

use super::required_path;

pub fn new(args: impl Iterator<Item = OsString>) -> Result<()> {
    let (path, name) = new_args(args)?;
    let name = name
        .or_else(|| {
            path.file_name()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        })
        .ok_or_else(|| anyhow!("project name is required"))?;
    let project = StudioProject::create(&path, name)?;
    crate::code::trust::trust(project.root())?;
    println!("Created {} at {}", project.manifest().name, path.display());
    Ok(())
}

fn new_args(
    mut args: impl Iterator<Item = OsString>,
) -> Result<(std::path::PathBuf, Option<String>)> {
    let path = required_path(args.next(), "project path")?;
    let mut name = None;
    while let Some(arg) = args.next() {
        let arg = arg
            .into_string()
            .map_err(|_| anyhow!("project name is not valid UTF-8"))?;
        let value = if arg == "--name" {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow!("--name requires a value"))?
        } else if arg.starts_with("--") {
            bail!("unknown option {arg} (usage: new <directory> [name] or --name <name>)");
        } else {
            arg
        };
        if name.replace(value).is_some() {
            bail!("expected at most one project name");
        }
    }
    Ok((path, name))
}

pub fn inspect(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = required_path(args.next(), "project path")?;
    let place = args.next().and_then(|value| value.into_string().ok());
    let project = match place {
        Some(key) => StudioProject::open_scene(&path, &key)?,
        None => StudioProject::open(&path)?,
    };
    println!("Project: {}", project.manifest().name);
    if let Some(key) = project.scene_key() {
        println!("Place: {key}");
    }
    if let Some(game) = project.game() {
        println!("Game: {}", game.name);
        for entry in &game.scenes {
            let mut marks = Vec::new();
            if entry.key == game.start {
                marks.push("start");
            }
            if Some(entry.key.as_str()) == project.scene_key() {
                marks.push("open");
            }
            let tags = if entry.tags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", entry.tags.join(", "))
            };
            let marks = if marks.is_empty() {
                String::new()
            } else {
                format!(" ({})", marks.join(", "))
            };
            println!("  {}: {}{tags}{marks}", entry.key, entry.title);
        }
    }
    for source in project.sources() {
        println!("Source: {}", source.display());
    }
    println!("Instances: {}", project.document().arena().iter().count());
    let project_id = project.project_id();
    println!(
        "Project ID: {}",
        if project_id.is_empty() {
            "none"
        } else {
            project_id
        }
    );
    Ok(())
}

pub fn classes() {
    for class in creatable_classes() {
        println!("{}", class.name);
    }
}

pub fn insert(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = required_path(args.next(), "project path")?;
    let requested = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| anyhow!("class name is required"))?;
    let class = creatable_classes()
        .into_iter()
        .find(|class| class.name.eq_ignore_ascii_case(&requested))
        .ok_or_else(|| anyhow!("invalid class {requested:?}: not a creatable engine class"))?;
    let mut project = StudioProject::open(&path)?;
    let id = project.document_mut().insert_instance(class.id, None)?;
    project.save_by_command()?;
    println!("Inserted {} {id} into {}", class.name, path.display());
    Ok(())
}

pub fn insert_object(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = required_path(args.next(), "project path")?;
    let preset = match args.next().and_then(|value| value.into_string().ok()) {
        None => Recipe::Block,
        Some(name) => Recipe::ALL
            .into_iter()
            .find(|preset| preset.key().eq_ignore_ascii_case(&name))
            .ok_or_else(|| {
                let known: Vec<&str> = Recipe::ALL.iter().map(|preset| preset.key()).collect();
                anyhow!(
                    "invalid preset {name:?}: expected one of {}",
                    known.join(", ")
                )
            })?,
    };
    let mut project = StudioProject::open(&path)?;
    let id = project.document_mut().insert_object(preset, None)?;
    project.save_by_command()?;
    println!("Inserted {} {id} into {}", preset.key(), path.display());
    Ok(())
}

#[cfg(test)]
mod new_tests {
    use super::new_args;

    fn parse(args: &[&str]) -> anyhow::Result<(std::path::PathBuf, Option<String>)> {
        new_args(args.iter().map(std::ffi::OsString::from))
    }

    #[test]
    fn new_reads_name_positionally_or_by_flag() {
        assert_eq!(parse(&["game"]).unwrap().1, None);
        assert_eq!(
            parse(&["game", "Smoke"]).unwrap().1.as_deref(),
            Some("Smoke")
        );
        assert_eq!(
            parse(&["game", "--name", "Smoke Test"])
                .unwrap()
                .1
                .as_deref(),
            Some("Smoke Test")
        );
    }

    #[test]
    fn new_project_is_trusted() {
        let folder = asterune_testkit::scratch("cli-new-trusted");
        crate::session::pin_state_for_test(Some(folder.join("state")));
        let root = folder.join("Orbs");
        super::new([root.clone().into_os_string()].into_iter()).unwrap();
        assert!(crate::code::trust::trusted(&root));
        assert!(!crate::code::trust::trusted(&folder.join("Other")));
        crate::session::pin_state_for_test(None);
    }

    #[test]
    fn new_rejects_unknown_flags_and_duplicate_names() {
        assert!(parse(&["game", "--title", "x"]).is_err());
        assert!(parse(&["game", "--name"]).is_err());
        assert!(parse(&["game", "a", "--name", "b"]).is_err());
    }
}
