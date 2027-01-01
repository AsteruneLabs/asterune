use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use asterune_game_core::assets::AssetPath;
use asterune_game_core::instance::object::Pose;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_studio::{StudioProject, library};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().context("source model or export folder")?);
    let destination = PathBuf::from(args.next().context("new project directory")?);
    let mut options = asterune_mesh_import::ImportOptions::default();
    let mut sun_only = false;
    let mut clock: Option<f32> = None;
    let mut spawn: Option<glam::Vec3> = None;
    let mut args = args.peekable();
    while let Some(flag) = args.next() {
        match flag.to_string_lossy().as_ref() {
            "--spawn" => {
                let text = args.next().context("--spawn needs x,y,z")?;
                let values: Vec<f32> = text
                    .to_string_lossy()
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
                anyhow::ensure!(values.len() == 3, "--spawn needs x,y,z");
                spawn = Some(glam::Vec3::new(values[0], values[1], values[2]));
            }
            "--clock" => {
                clock = Some(
                    args.next()
                        .context("--clock needs hours")?
                        .to_string_lossy()
                        .parse()?,
                )
            }
            "--sun-only" => sun_only = true,
            "--no-lights" => options.lights = false,
            "--no-emissive-lights" => options.emissive_lights = Some(false),
            "--emissive-lights" => options.emissive_lights = Some(true),
            "--no-environment" => options.environment = Some(false),
            "--environment" => options.environment = Some(true),
            other => anyhow::bail!("unknown flag {other}"),
        }
    }
    let start = Instant::now();
    let mut plan = asterune_mesh_import::import_path(&source, &options)?;
    if sun_only {
        plan.environment = None;
    }
    println!(
        "{}; {} textures ({:.1} MiB); prepared in {:.3}s",
        plan.report.summary(),
        plan.report.textures,
        plan.report.texture_bytes as f64 / 1048576.0,
        start.elapsed().as_secs_f64()
    );
    println!(
        "{} light(s), {} surface light(s), {} camera(s), sun {}, environment {}",
        plan.report.lights,
        plan.report.surface_lights,
        plan.report.cameras,
        plan.sun.is_some(),
        plan.environment
            .as_ref()
            .map_or("none".to_owned(), |e| format!(
                "{} ×{:.3} turned {:.1}°",
                e.texture.name, e.brightness, e.rotation
            ))
    );
    for warning in &plan.report.warnings {
        println!("note: {warning}");
    }
    println!(
        "bounds {:?} .. {:?}",
        plan.report.bounds.0.to_array(),
        plan.report.bounds.1.to_array()
    );
    for camera in &plan.cameras {
        let target = camera.position + camera.rotation * glam::Vec3::new(0.0, 0.0, -20.0);
        println!(
            "camera {}: ASTERUNE_CAPTURE_VIEW={:.2},{:.2},{:.2}:{:.2},{:.2},{:.2} (fov {:.1})",
            camera.name,
            camera.position.x,
            camera.position.y,
            camera.position.z,
            target.x,
            target.y,
            target.z,
            camera.fov
        );
    }
    let mut project = StudioProject::create(&destination, &plan.report.name)?;
    let root = library::root(&project);
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    let stage = Instant::now();
    project.document_mut().import_model_with_assets(
        &plan,
        Some(world_root),
        Pose::IDENTITY,
        Some(&root),
    )?;
    if let Some(at) = spawn {
        project.document_mut().edit("Spawn", move |arena| {
            use asterune_game_core::instance::object::ObjectComponent;
            let id = arena.allocate(ClassId::Object, "SpawnLocation", InstanceComponent::None);
            if let Some(node) = arena.get_mut(id) {
                node.component = InstanceComponent::Object(ObjectComponent::block(
                    Pose::at(at),
                    glam::Vec3::new(4.0, 1.0, 2.0),
                    [0.37, 0.37, 0.37, 1.0],
                ));
            }
            arena.note_component_replaced(id);
            let _ = arena.set_parent(id, Some(world_root));
            if let Some(key) = arena.component_key("SpawnPoint") {
                let _ = arena.add_component(id, key, &[]);
            }
            Ok(())
        })?;
    }
    if let Some(hours) = clock {
        let lighting = project
            .document()
            .arena()
            .iter()
            .find(|n| n.class == ClassId::Environment)
            .unwrap()
            .id;
        project.document_mut().edit("Clock", move |arena| {
            if let Some(InstanceComponent::Environment(record)) =
                arena.get_mut(lighting).map(|node| &mut node.component)
            {
                record.record.clock_time = hours;
            }
            Ok(())
        })?;
    }
    println!(
        "installed and grafted in {:.3}s",
        stage.elapsed().as_secs_f64()
    );
    let made = object_count(&project);
    let stage = Instant::now();
    project.save()?;
    println!("saved in {:.3}s", stage.elapsed().as_secs_f64());
    drop(project);
    let stage = Instant::now();
    let loaded = StudioProject::open(&destination)?;
    let mut surfaces = 0;
    for node in loaded.document().arena().iter() {
        if let Some(surface) = loaded
            .document()
            .arena()
            .object(node.id)
            .and_then(|object| object.renderable.as_ref()?.surface.as_deref())
        {
            surfaces += 1;
            for (_, content) in surface.maps() {
                if content.is_empty() {
                    continue;
                }
                let path = AssetPath::parse(content)?;
                ensure!(
                    path.join(&root).is_file(),
                    "missing saved texture {content}"
                );
            }
        }
    }
    let kept = object_count(&loaded);
    ensure!(
        kept == made,
        "{made} Objects were saved and {kept} came back"
    );
    println!(
        "reloaded {kept} Objects and {surfaces} materials in {:.3}s; all textures resolve",
        stage.elapsed().as_secs_f64()
    );
    println!("Project: {}", destination.display());
    Ok(())
}

fn object_count(project: &StudioProject) -> usize {
    let arena = project.document().arena();
    arena
        .iter()
        .filter(|node| node.class == ClassId::Object)
        .count()
}
