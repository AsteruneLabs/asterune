use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{
    ClassId, FoliageComponent, FoliagePlacement, FoliageType, InstanceComponent,
};
use asterune_game_core::{World, game, layout};
use glam::{Quat, Vec3};
use serde::Deserialize;

#[path = "support/project.rs"]
mod project;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    region: [f32; 4],
    top: f32,
    #[serde(default)]
    clear: Vec<[f32; 3]>,
    #[serde(default)]
    stream_distance: f32,
    types: Vec<Planted>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Planted {
    name: String,
    mesh: String,
    spacing: f32,
    scale: [f32; 2],
    #[serde(default)]
    align: f32,
    #[serde(default)]
    wind: f32,
    cull: f32,
    #[serde(default)]
    shadow: f32,
    #[serde(default)]
    trunk: [f32; 2],
    materials: Vec<String>,
    slope: [f32; 2],
    height: [f32; 2],
    #[serde(default)]
    clumps: Option<[f32; 2]>,
    #[serde(default)]
    near_water: Option<f32>,
    #[serde(default)]
    region: Option<[f32; 4]>,
}

fn hash(a: i32, b: i32, seed: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B1)
        ^ (b as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) >> 8) as f32 / (1u32 << 24) as f32
}

fn clumps(x: f32, z: f32, size: f32, seed: u32) -> f32 {
    let octave = |x: f32, z: f32, seed: u32| {
        let (i, j) = (x.floor(), z.floor());
        let (u, v) = (x - i, z - j);
        let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
        let at = |a: i32, b: i32| hash(i as i32 + a, j as i32 + b, seed);
        let near = at(0, 0) + (at(1, 0) - at(0, 0)) * u;
        let far = at(0, 1) + (at(1, 1) - at(0, 1)) * u;
        near + (far - near) * v
    };
    octave(x / size, z / size, seed) * 0.65
        + octave(x / size * 2.7, z / size * 2.7, seed ^ 0x51) * 0.35
}

fn main() -> Result<()> {
    let usage = "usage: grow_foliage <project> <plan.json>";
    let [root, plan] = <[PathBuf; 2]>::try_from(
        std::env::args_os()
            .skip(1)
            .map(PathBuf::from)
            .collect::<Vec<_>>(),
    )
    .map_err(|_| anyhow!(usage))?;
    let started = std::time::Instant::now();
    let plan: Plan = serde_json::from_slice(&std::fs::read(&plan)?)
        .with_context(|| plan.display().to_string())?;
    let start = game::read_manifest(&root)
        .map_err(|error| anyhow!("{error}"))?
        .start;
    asterune_game_core::blobs::set_project_dir(Some(root.clone()));
    let load = |context| {
        let (built, files) =
            layout::read_scene_world(&root, &start).map_err(|error| anyhow!("{error}"))?;
        for warning in &files.warnings {
            eprintln!("{warning}");
        }
        World::from_instance_arena(context, built.instances().share())
            .map_err(|error| anyhow!("{error:?}"))
    };

    let mut live = load(RuntimeContext::Server)?;
    for frame in 0.. {
        live.step(1.0 / 60.0);
        if frame > 4 && !live.waters().is_settling() {
            break;
        }
        if frame > 20_000 {
            bail!("the water does not settle");
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    println!("ground and water settled in {:.1?}", started.elapsed());
    let ground = live.ground().context("the place has no terrain")?;
    let waters = live.waters();
    let wet = |at: Vec3| waters.at(at, 0.4).is_some();

    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let mut foliage = FoliageComponent {
        types: Vec::new(),
        stream_distance: plan.stream_distance,
        ..Default::default()
    };
    for (kind, planted) in plan.types.iter().enumerate() {
        foliage.types.push(
            FoliageType {
                name: planted.name.clone(),
                shapes: Vec::new(),
                density: 100.0 / (planted.spacing * planted.spacing),
                scale_min: planted.scale[0],
                scale_max: planted.scale[1],
                align: planted.align,
                wind: planted.wind,
                cull_distance: planted.cull,
                shadow_distance: planted.shadow,
                trunk_radius: planted.trunk[0],
                trunk_height: planted.trunk[1],
                mesh: planted.mesh.clone(),
                ..FoliageType::default()
            }
            .sanitized(),
        );
        let seed = kind as u32 * 97 + 13;
        let [x0, z0, x1, z1] = planted.region.unwrap_or(plan.region);
        let cells = |low: f32, high: f32| {
            (low / planted.spacing).floor() as i32..(high / planted.spacing).ceil() as i32
        };
        let along = |j: i32| {
            let mut rows = Vec::new();
            for i in cells(x0, x1) {
                let part = |n: u32| hash(i, j, seed + n);
                let x = (i as f32 + part(0)) * planted.spacing;
                let z = (j as f32 + part(1)) * planted.spacing;
                if let Some([size, share]) = planted.clumps {
                    let inside = clumps(x, z, size, seed ^ 0x77) - (0.78 - share * 0.56);
                    if inside * 6.0 < part(2) {
                        continue;
                    }
                }
                if plan
                    .clear
                    .iter()
                    .any(|[cx, cz, r]| (x - cx).powi(2) + (z - cz).powi(2) < r * r)
                {
                    continue;
                }
                let Some(hit) = ground.raycast(
                    Vec3::new(x, plan.top, z),
                    Vec3::NEG_Y,
                    plan.top - planted.height[0],
                ) else {
                    continue;
                };
                let at = hit.point;
                let slope = hit.normal.y.clamp(-1.0, 1.0).acos().to_degrees();
                if at.y > planted.height[1]
                    || slope < planted.slope[0]
                    || slope > planted.slope[1]
                    || wet(at)
                {
                    continue;
                }
                let name = ground.field().palette().name(hit.material);
                if !planted.materials.iter().any(|wanted| wanted == name) {
                    continue;
                }
                if let Some(reach) = planted.near_water
                    && !(0..12).any(|turn| {
                        let angle = turn as f32 * std::f32::consts::TAU / 12.0;
                        let by = Vec3::new(angle.cos(), 0.0, angle.sin()) * reach;
                        wet(at + by - Vec3::Y * 0.2)
                    })
                {
                    continue;
                }
                let upright = Quat::from_rotation_y(part(3) * std::f32::consts::TAU);
                let tilt = Quat::from_rotation_arc(Vec3::Y, hit.normal);
                rows.push(FoliagePlacement {
                    kind: kind as u8,
                    position: at,
                    rotation: Quat::IDENTITY.slerp(tilt, planted.align) * upright,
                    scale: (part(4) * 255.0).round() as u8,
                });
            }
            rows
        };
        let lines: Vec<i32> = cells(z0, z1).collect();
        let share = lines.len().div_ceil(threads).max(1);
        let rows: Vec<FoliagePlacement> = std::thread::scope(|scope| {
            let running: Vec<_> = lines
                .chunks(share)
                .map(|lines| {
                    scope.spawn(|| lines.iter().flat_map(|j| along(*j)).collect::<Vec<_>>())
                })
                .collect();
            running
                .into_iter()
                .flat_map(|lines| lines.join().expect("a planter"))
                .collect()
        });
        println!(
            "{}: {} ({:.1?})",
            planted.name,
            rows.len(),
            started.elapsed()
        );
        foliage.add(rows);
    }

    let mut place = load(RuntimeContext::Studio)?;
    let before: Vec<_> = place
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::Foliage)
        .map(|node| node.id)
        .collect();
    for id in before {
        let _ = place.instances_mut().destroy(id);
    }
    let world = place.world_root_id();
    let id = place
        .create_instance(ClassId::Foliage)
        .context("a Foliage")?;
    let node = place.node_mut(id).expect("just made");
    node.name = "Plants".to_owned();
    node.component = InstanceComponent::Foliage(Box::new(foliage));
    place.set_instance_parent(id, Some(world));
    project::write(&root, None, None, place.instances().share())
}
