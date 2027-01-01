use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_game_core::layout::{self, Changes, ReadOptions, SaveOptions};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("old") => old(Path::new(args.get(1).context("old <world.astx>")?)),
        Some("new") => new(
            Path::new(args.get(1).context("new <project> [place] [--eager]")?),
            args.get(2)
                .map(String::as_str)
                .filter(|key| !key.starts_with("--"))
                .unwrap_or("main"),
            args.iter().any(|arg| arg == "--eager"),
        ),
        Some("synth") => synth(Path::new(args.get(1).context("synth <out>")?), &args[2..]),
        _ => bail!(
            "usage: project_bench old <world.astx> | new <project> [place] | synth <out> [options]"
        ),
    }
}

fn ms(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1000.0)
}

fn resident_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<f64>().ok())
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

fn best<T>(runs: usize, mut work: impl FnMut() -> T) -> (Duration, T) {
    let mut best = Duration::MAX;
    let mut last = None;
    for _ in 0..runs {
        let started = Instant::now();
        let value = work();
        best = best.min(started.elapsed());
        last = Some(value);
    }
    (best, last.expect("at least one run"))
}

fn old(world: &Path) -> Result<()> {
    use asterune_game_core::serialize::{load_astx, save_astx};
    let bytes = std::fs::read(world)?;
    println!(
        "old format: {} ({:.1} MB)",
        world.display(),
        bytes.len() as f64 / 1e6
    );
    let started = Instant::now();
    let _arena = load_astx(&bytes).expect("loads");
    println!(
        "open (load_astx, decode + bake every mesh): {}",
        ms(started.elapsed())
    );
    let (again, arena) = best(3, || {
        drop(load_astx(&bytes).expect("loads"));
        load_astx(&bytes).expect("loads")
    });
    let _ = arena;
    println!(
        "open again in the same process (bakes shared in memory): {}",
        ms(again / 2)
    );
    let _arena = load_astx(&bytes).expect("loads");
    let arena = _arena;
    let (save, saved) = best(3, || save_astx(&arena).expect("saves"));
    println!(
        "save (whole place, zstd + SHA-256): {} ({:.1} MB)",
        ms(save),
        saved.len() as f64 / 1e6
    );
    let (snapshot, _) = best(3, || {
        let bytes = save_astx(&arena).expect("saves");
        load_astx(&bytes).expect("loads")
    });
    println!(
        "Play snapshot (write + the playtest's read): {}",
        ms(snapshot)
    );
    println!("resident: {:.0} MB", resident_mb());
    Ok(())
}

fn new(root: &Path, key: &str, eager: bool) -> Result<()> {
    {
        let (stored, uncompressed) = blob_sizes(root);
        println!(
            "blobs: {:.1} MB stored, {:.1} MB of mesh data uncompressed",
            stored as f64 / 1e6,
            uncompressed as f64 / 1e6
        );
    }
    let root = asterune_fs::canonicalize(root)?;
    asterune_game_core::blobs::set_project_dir(Some(root.clone()));
    let store = asterune_game_core::blobs::BlobStore::of_project(&root);
    let options = ReadOptions {
        blobs: eager.then_some(&store as &dyn asterune_game_core::blobs::BlobSource),
        ..ReadOptions::default()
    };
    let cache = layout::cache::cache_dir(&root);
    let _ = std::fs::remove_dir_all(&cache);
    let (bakes0, _) = asterune_game_core::instance::geometry::cooked::counters();
    let started = Instant::now();
    let (world, files, stats) =
        layout::read_scene_world_with(&root, key, &options).map_err(|e| anyhow!("{e}"))?;
    let cold = started.elapsed();
    let (bakes1, _) = asterune_game_core::instance::geometry::cooked::counters();
    println!(
        "cold open (no cache): {} — {} files, {} parsed, {} instances, {} mesh bakes",
        ms(cold),
        stats.files,
        stats.parsed,
        stats.instances,
        bakes1 - bakes0
    );
    let started = Instant::now();
    asterune_game_core::blobs::flush_background();
    println!(
        "  (the cache it wrote in the background took {} more)",
        ms(started.elapsed())
    );
    drop(world);
    drop(files);
    let (_, hits0) = asterune_game_core::instance::geometry::cooked::counters();
    let (warm, (world, files, stats)) = best(3, || {
        layout::read_scene_world_with(&root, key, &options).expect("reads")
    });
    let (bakes2, hits1) = asterune_game_core::instance::geometry::cooked::counters();
    println!(
        "warm open: {} — {} parsed, {} from cache, mesh bakes {}, cooked hits {} (3 runs)",
        ms(warm),
        stats.parsed,
        stats.cached,
        bakes2 - bakes1,
        hits1 - hits0
    );
    println!(
        "resident after open: {:.0} MB ({} meshes resident)",
        resident_mb(),
        if eager { "every" } else { "no" }
    );
    let (snapshot, bytes) = best(3, || {
        asterune_game_core::serialize::save_astx_local(world.instances(), &[]).expect("serializes")
    });
    println!(
        "whole-place local snapshot (a server's copy for local clients): {} ({:.1} MB; {} meshes made resident by the open so far)",
        ms(snapshot),
        bytes.len() as f64 / 1_048_576.0,
        asterune_game_core::instance::geometry::lazy_loads()
    );

    let mut world = world;
    let mut files = files;
    let part = world
        .instances()
        .iter()
        .find(|node| {
            matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some())
                && node.unique_id.is_some()
        })
        .map(|node| node.id);
    if let Some(part) = part {
        if let Some(mut pose) = world.world_pose(part) {
            pose.position.x += 1.0;
            world.instances_mut().set_world_frame(part, pose);
        }
        let changed: HashSet<InstanceId> = [part].into();
        let started = Instant::now();
        let plan = layout::plan_save(
            &root,
            &files,
            world.instances(),
            Changes::Some {
                changed: &changed,
                touched: &HashSet::new(),
            },
            &SaveOptions::default(),
        )
        .map_err(|e| anyhow!("{e}"))?;
        let writes = plan.writes.len();
        files = layout::apply_plan(&root, plan, &mut |_| {}).map_err(|e| anyhow!("{e}"))?;
        println!(
            "save after moving one Object: {} ({writes} file written)",
            ms(started.elapsed())
        );
    }
    let script = world
        .instances()
        .iter()
        .find(|node| {
            matches!(node.component, InstanceComponent::Script(_))
                && node.class != ClassId::DataModel
        })
        .map(|node| node.id);
    if let Some(script) = script {
        if let Some(node) = world.instances_mut().get_mut(script)
            && let InstanceComponent::Script(source) = &mut node.component
        {
            source.source.push_str("\n-- edited\n");
        }
        let changed: HashSet<InstanceId> = [script].into();
        let started = Instant::now();
        let plan = layout::plan_save(
            &root,
            &files,
            world.instances(),
            Changes::Some {
                changed: &changed,
                touched: &HashSet::new(),
            },
            &SaveOptions::default(),
        )
        .map_err(|e| anyhow!("{e}"))?;
        let writes = plan.writes.len();
        files = layout::apply_plan(&root, plan, &mut |_| {}).map_err(|e| anyhow!("{e}"))?;
        println!(
            "save after editing one script: {} ({writes} file written)",
            ms(started.elapsed())
        );
    }
    let none = HashSet::new();
    let started = Instant::now();
    let plan = layout::plan_save(
        &root,
        &files,
        world.instances(),
        Changes::Some {
            changed: &none,
            touched: &HashSet::new(),
        },
        &SaveOptions::default(),
    )
    .map_err(|e| anyhow!("{e}"))?;
    println!(
        "save with nothing changed: {} ({} writes)",
        ms(started.elapsed()),
        plan.writes.len()
    );
    let _ = files;
    drop(world);
    studio(&root, key)
}

fn studio(root: &Path, key: &str) -> Result<()> {
    let mut project = asterune_studio_services::StudioProject::open_scene(root, key)?;
    let part = project
        .document()
        .arena()
        .iter()
        .find(|node| {
            matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some())
                && node.unique_id.is_some()
        })
        .map(|node| node.id)
        .context("a part")?;
    project.document_mut().set_reflected_property(
        part,
        "Renderable.Transparency",
        asterune_game_core::reflection::Variant::Float(
            0.1 + (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                % 800) as f64
                / 1000.0,
        ),
    )?;
    let parked = asterune_studio_services::scenes::OpenScenes::default();
    let (play, bundle) = best(3, || {
        asterune_studio_services::scenes::pack_open_game_local(&project, &parked)
            .expect("a playtest bundle")
    });
    println!(
        "Play (the playtest's bundle, one unsaved edit): {} ({:.1} KB)",
        ms(play),
        bundle.len() as f64 / 1024.0
    );
    let (recovery, overlay) = best(3, || project.recovery_overlay().expect("a recovery copy"));
    println!(
        "recovery copy of one edit: {} ({} files)",
        ms(recovery),
        overlay.len()
    );
    let started = Instant::now();
    project.save()?;
    println!(
        "Studio save of that edit (history kept): {} ({} files written)",
        ms(started.elapsed()),
        project.last_written().len()
    );
    let (play, _) = best(3, || {
        asterune_studio_services::scenes::pack_open_game_local(&project, &parked)
            .expect("a playtest bundle")
    });
    println!("Play with nothing unsaved: {}", ms(play));
    let file = project
        .files()
        .and_then(|files| {
            files
                .stored
                .values()
                .find(|stored| {
                    stored.storage == layout::Storage::Scene
                        && stored.path.contains("/World/")
                        && !stored.path.ends_with("/Terrain.json")
                })
                .map(|stored| stored.path.clone())
        })
        .context("a scene file")?;
    let path = root.join(&file);
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, text.replacen("{", "{\n\t\"tags\": [\"Pulled\"],", 1))?;
    let started = Instant::now();
    let pulled = project.pull_changed(
        std::slice::from_ref(&file),
        &Default::default(),
        &Default::default(),
    )?;
    println!(
        "external edit of one file taken in: {} ({} applied, {} conflicts, one undo step)",
        ms(started.elapsed()),
        pulled.applied.len(),
        pulled.conflicts.len()
    );
    Ok(())
}

fn synth(out: &Path, options: &[String]) -> Result<()> {
    let option = |name: &str, default: usize| -> usize {
        options
            .iter()
            .position(|o| o == name)
            .and_then(|at| options.get(at + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let instances = option("--instances", 10_000);
    let meshes = option("--meshes", 100);
    let mesh_kb = option("--mesh-kb", 64);
    let regions = option("--regions", 16);
    let places = option("--places", 1).max(1);
    if out.exists() {
        bail!("{} exists", out.display());
    }
    std::fs::create_dir_all(out.join("places"))?;
    std::fs::write(
        out.join(layout::MANIFEST_FILE),
        format!(
            "{{\n\t\"format\": 1,\n\t\"projectId\": \"synthetic-{instances}\",\n\t\"name\": \"Synthetic\",\n\t\"runtime\": {}\n}}\n",
            serde_json::to_string(
                &asterune_studio_services::project::application::new_project_runtime()
            )?
        ),
    )?;
    let started = Instant::now();
    let mut mesh_pool: Vec<asterune_game_core::instance::GeometryComponent> =
        Vec::with_capacity(meshes);
    let store = asterune_game_core::blobs::BlobStore::of_project(out);
    let mut large: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for index in 0..meshes {
        let piece = asterune_geometry::part_mesh(
            asterune_geometry::Shape::Ball,
            glam::Vec3::splat(1.0 + index as f32 * 0.001),
        );
        let mut seed = 0x9e37_79b9_7f4a_7c15u64 ^ index as u64;
        let mut jitter = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 * 0.02 - 0.01
        };
        let mut mesh = asterune_geometry::EditableMesh::new();
        let mut copy = 0;
        mesh_pool.push(asterune_game_core::instance::GeometryComponent::from_mesh(
            piece.clone(),
        ));
        while copy == 0 || asterune_geometry::encode_mesh(&mesh).len() < mesh_kb * 1024 {
            let batch = copy.clamp(1, 256);
            for _ in 0..batch {
                let mut moved = piece.clone();
                for position in &mut moved.positions {
                    *position += glam::Vec3::new(jitter(), jitter(), jitter());
                }
                moved.translate(glam::Vec3::new(
                    1.3 * copy as f32,
                    0.07 * (index % 7) as f32,
                    0.0,
                ));
                mesh.append(&moved);
                copy += 1;
            }
        }
        let bytes = asterune_geometry::encode_mesh(&mesh);
        let hash = asterune_game_core::blobs::BlobHash::of(&bytes);
        store
            .write_hashed(asterune_game_core::blobs::BlobKind::Mesh, hash, &bytes)
            .map_err(|e| anyhow!("{e}"))?;
        let small =
            asterune_game_core::blobs::BlobHash::of(&asterune_geometry::encode_mesh(&piece));
        large.insert(small.to_hex(), hash.to_hex());
    }
    for place in 0..places {
        let key = if places == 1 {
            "main".to_owned()
        } else {
            format!("place-{place}")
        };
        std::fs::create_dir_all(out.join("places").join(&key))?;
        let (mut world, files, _) = layout::read_scene_world_with(
            out,
            &key,
            &ReadOptions {
                cache: false,
                ..Default::default()
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
        let world_root = world.world_root_id();
        let per_model = 100usize;
        let mut model = None;
        for index in 0..instances / places {
            if index % per_model == 0 {
                let arena = world.instances_mut();
                let id = arena.allocate(
                    ClassId::Object,
                    format!("Model{}", index / per_model),
                    InstanceComponent::Object(Default::default()),
                );
                arena.set_parent(id, Some(world_root)).ok();
                model = Some(id);
            }
            let id = world.spawn(
                asterune_game_core::world_api::Object::block()
                    .anchored()
                    .at(glam::Vec3::new(
                        (index % 300) as f32 * 4.0,
                        1.0,
                        (index / 300) as f32 * 4.0,
                    )),
            );
            let _ = world.instances_mut().set_parent(id, model);
            let mesh = mesh_pool[index % meshes.max(1)].clone();
            world.instances_mut().edit_builtin(
                id,
                asterune_game_core::instance::object::ComponentKind::Geometry,
                |object| {
                    if let Some(geometry) = object.geometry.as_mut() {
                        geometry.source =
                            asterune_game_core::instance::object::GeometrySource::Mesh(Box::new(
                                mesh,
                            ));
                    }
                },
            );
        }
        if let Some(terrain) = world.terrain_mut() {
            let side = (regions as f64).sqrt().ceil() as i32;
            for r in 0..regions as i32 {
                let corner = glam::IVec2::new(r % side, r / side) * 256;
                asterune_game_core::terrain::landscape::flat(
                    &mut terrain.field,
                    corner,
                    corner + 128,
                    1.0,
                    asterune_core_types::terrain::TerrainMaterial::GRASS,
                );
            }
        }
        layout::write_scene(out, &files, world.instances_mut(), true)
            .map_err(|e| anyhow!("{e}"))?;
    }
    asterune_game_core::blobs::flush_background();
    let mut stack = vec![out.join("places")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                let text = std::fs::read_to_string(&path)?;
                if !text.contains("\"Mesh\"") {
                    continue;
                }
                let mut out_text = String::with_capacity(text.len());
                let mut rest = text.as_str();
                while let Some(at) = rest.find("\"Mesh\": \"") {
                    let start = at + "\"Mesh\": \"".len();
                    out_text.push_str(&rest[..start]);
                    let hex = &rest[start..start + 32];
                    out_text.push_str(large.get(hex).map_or(hex, String::as_str));
                    rest = &rest[start + 32..];
                }
                out_text.push_str(rest);
                std::fs::write(&path, out_text)?;
            }
        }
    }
    for small in large.keys() {
        if let Some(hash) = asterune_game_core::blobs::BlobHash::parse(small) {
            let path = out
                .join("blobs")
                .join(&small[..2])
                .join(format!("{small}.mesh"));
            let _ = (hash, std::fs::remove_file(path));
        }
    }
    let _ = std::fs::remove_dir_all(layout::cache::cache_dir(out));
    let (stored, uncompressed) = blob_sizes(out);
    println!(
        "synthetic project at {} in {:.1}s: {instances} instances, {meshes} meshes ({:.1} MB of blobs stored, {:.1} MB of mesh data uncompressed), {regions} regions",
        out.display(),
        started.elapsed().as_secs_f64(),
        stored as f64 / 1e6,
        uncompressed as f64 / 1e6
    );
    let _: Option<PathBuf> = None;
    Ok(())
}

fn blob_sizes(root: &Path) -> (u64, u64) {
    use std::io::Read;
    let (mut stored, mut uncompressed) = (0u64, 0u64);
    for (_, _, path) in asterune_game_core::blobs::BlobStore::of_project(root).list() {
        stored += std::fs::metadata(&path).map_or(0, |m| m.len());
        let mut header = [0u8; 20];
        if std::fs::File::open(&path)
            .and_then(|mut file| file.read_exact(&mut header))
            .is_ok()
        {
            uncompressed += u64::from_le_bytes(header[12..20].try_into().expect("eight bytes"));
        }
    }
    (stored, uncompressed)
}
