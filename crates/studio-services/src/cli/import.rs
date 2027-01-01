use std::ffi::OsString;

use crate::{StudioProject, library};
use anyhow::{Result, anyhow, bail};

use super::required_path;

pub fn import(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    use asterune_mesh_import::{Grouping, ImportOptions, Polygons, UpAxis};

    let project_path = required_path(args.next(), "project path")?;
    let model = required_path(args.next(), "model path")?;

    let mut place: Option<String> = None;
    let mut into: Option<String> = None;
    let mut options = ImportOptions::default();
    let mut dry_run = false;
    while let Some(flag) = args.next().and_then(|value| value.into_string().ok()) {
        let mut value = || {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--scene" => place = Some(value()?),
            "--into" => into = Some(value()?),
            "--scale" => options.scale = value()?.parse()?,
            "--fit" => options.fit = Some(value()?.parse()?),
            "--group" => {
                let name = value()?;
                options.grouping = Grouping::from_name(&name).ok_or_else(|| {
                    anyhow!("invalid grouping {name:?}: expected faithful, material, or single")
                })?;
            }
            "--up" => {
                options.up = match value()?.as_str() {
                    "y" | "Y" => Some(UpAxis::Y),
                    "z" | "Z" => Some(UpAxis::Z),
                    other => bail!("invalid up axis {other:?}: expected y or z"),
                }
            }
            "--weld" => options.weld = Some(value()?.parse()?),
            "--no-skeleton" => options.skeleton = false,
            "--no-animations" => options.animations = false,
            "--keep-triangles" => options.polygons = Polygons::Keep,
            "--no-materials" => options.materials = false,
            "--unanchored" => options.anchored = false,
            "--no-colliders" => options.colliders = false,
            "--no-lights" => options.lights = false,
            "--no-cameras" => options.cameras = false,
            "--no-emissive-lights" => options.emissive_lights = Some(false),
            "--emissive-lights" => options.emissive_lights = Some(true),
            "--emissive-light-scale" => options.emissive_light_scale = value()?.parse()?,
            "--max-surface-lights" => options.max_surface_lights = Some(value()?.parse()?),
            "--environment" => options.environment = Some(true),
            "--no-environment" => options.environment = Some(false),
            "--dry-run" => dry_run = true,
            other => bail!("unknown flag {other:?}"),
        }
    }

    let plan = asterune_mesh_import::import_path(&model, &options)?;
    println!("{}", plan.report.summary());
    println!(
        "  {} materials, {} textures ({:.1} MiB)",
        plan.report.materials,
        plan.report.textures,
        plan.report.texture_bytes as f64 / 1048576.0
    );
    for warning in &plan.report.warnings {
        println!("  note: {warning}");
    }
    if plan.report.rebuilt.0 > 0 {
        println!(
            "  rebuilt {} triangle(s) into {} polygon(s)",
            plan.report.rebuilt.0, plan.report.rebuilt.1
        );
    }
    if dry_run {
        return Ok(());
    }

    let mut project = match &place {
        Some(key) => StudioProject::open_scene(&project_path, key)?,
        None => StudioProject::open(&project_path)?,
    };
    let parent = {
        let document = project.document();
        let wanted = into.as_deref().unwrap_or("World");
        document
            .arena()
            .child_ids(document.root())
            .iter()
            .copied()
            .find(|id| {
                document
                    .arena()
                    .get(*id)
                    .is_some_and(|node| node.name == wanted)
            })
            .ok_or_else(|| anyhow!("parent instance {wanted:?} not found in scene"))?
    };
    let assets_root = library::root(&project);
    let origin = project.document().import_origin(parent, glam::Vec3::ZERO);
    let imported = project.document_mut().import_model_with_assets(
        &plan,
        Some(parent),
        origin,
        Some(&assets_root),
    )?;
    project.save_by_command()?;
    println!(
        "Imported {} as {} part(s) into {}",
        plan.report.name,
        imported.parts,
        project_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::history;

    #[test]
    fn repeated_imports_preserve_save_history() {
        let root = asterune_testkit::scratch("cli-import-history");
        let mut project = StudioProject::create(&root, "Imports").unwrap();
        project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        project.save().unwrap();
        drop(project);
        let saved = history::list(&root).remove(0).id;
        let model = root.join("panel.obj");
        std::fs::write(&model, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        for _ in 0..history::DEFAULT_KEEP + 1 {
            import([root.clone().into(), model.clone().into()].into_iter()).unwrap();
        }
        let versions = history::list(&root);
        assert_eq!(versions.len(), history::DEFAULT_KEEP + 1);
        assert_eq!(versions.last().unwrap().id, saved);
        std::fs::remove_dir_all(root).unwrap();
    }
}
