use asterune_game_core::World;
use asterune_game_core::instance::object::Shape;
use asterune_game_core::instance::terrain::TerrainField;
use asterune_game_core::instance::terrain::generate::{Biome, GenerateOptions};
use asterune_game_core::instance::{
    ClassId, FoliageComponent, FoliageShape, FoliageType, InstanceComponent, foliage_scatter,
};
use asterune_game_core::terrain::generate::generate;
use asterune_game_core::terrain::query;
use glam::{Quat, Vec3};

const HALF: f32 = 768.0;
const TREES: usize = 300_000;
const BUSHES: usize = 450_000;
const ROCKS: usize = 250_000;

fn ground(
    field: &TerrainField,
    top: f32,
    bottom: f32,
) -> impl Fn(f32, f32) -> Option<(f32, Vec3)> + '_ {
    move |x, z| {
        let height = query::surface_height(field, x, z, top, bottom)?;
        Some((height, query::normal_at(field, Vec3::new(x, height, z))))
    }
}

fn main() -> anyhow::Result<()> {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "engine/dev/places/foliage/forest.astx".to_owned());
    let started = std::time::Instant::now();
    let mut world = World::new();
    let root = world.world_root_id();

    let terrain = match world.terrain_id() {
        Some(id) => id,
        None => {
            let id = world.create_instance(ClassId::Terrain).expect("a Terrain");
            assert!(world.set_instance_parent(id, Some(root)));
            id
        }
    };
    let options = GenerateOptions {
        min: Vec3::new(-HALF, -20.0, -HALF),
        max: Vec3::new(HALF, 60.0, HALF),
        seed: 7,
        biomes: vec![Biome::Plains, Biome::Hills],
        biome_size: 400.0,
        amplitude: 0.6,
        caves: false,
        erosion: 0.5,
        sea_level: 0.0,
    };
    if let Some(InstanceComponent::Terrain(t)) = world.node_mut(terrain).map(|n| &mut n.component) {
        let made = generate(&mut t.field, &options);
        eprintln!("terrain: {} tiles", made.tiles);
    }

    let storage = world
        .data_model
        .get_service(ClassId::Shared)
        .expect("Shared");
    let oak = FoliageType::tree("Oak", 9.0);
    let model = world.create_instance(ClassId::Object).expect("a Model");
    world.instances_mut().get_mut(model).expect("made").name = "Oak".to_owned();
    assert!(world.set_instance_parent(model, Some(storage)));
    for (index, part) in oak.shapes.iter().enumerate() {
        let id = world.spawn(
            asterune_game_core::world_api::ObjectSpec::preset(Shape::from_wire_id(part.shape))
                .size(Vec3::from_array(part.size))
                .transform(asterune_game_core::world_api::Transform::new(
                    Vec3::from_array(part.offset),
                    Quat::from_array(part.rotation),
                ))
                .color(asterune_game_core::world_api::Color::from_array(part.color))
                .anchored(),
        );
        world.instances_mut().get_mut(id).expect("made").name =
            if index == 0 { "Trunk" } else { "Canopy" }.to_owned();
        assert!(world.set_instance_parent(id, Some(model)));
    }

    let mut types = vec![
        FoliageType {
            template: "Shared/Oak".to_owned(),
            ..oak
        },
        FoliageType {
            name: "Bush".to_owned(),
            shapes: vec![FoliageShape {
                shape: Shape::Ball as u8,
                color: [0.13, 0.30, 0.09],
                size: [2.2, 1.6, 2.2],
                offset: [0.0, 0.6, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sways: true,
            }],
            wind: 0.05,
            cull_distance: 600.0,
            impostor_distance: 120.0,
            ..FoliageType::default()
        },
        FoliageType {
            name: "Rock".to_owned(),
            shapes: vec![FoliageShape {
                shape: Shape::Block as u8,
                color: [0.42, 0.41, 0.38],
                size: [1.6, 0.9, 1.2],
                offset: [0.0, 0.25, 0.0],
                rotation: Quat::from_euler(glam::EulerRot::XYZ, 0.2, 0.0, 0.15).to_array(),
                sways: false,
            }],
            align: 1.0,
            cull_distance: 500.0,
            scale_min: 0.5,
            scale_max: 1.8,
            ..FoliageType::default()
        },
    ];
    for t in &mut types {
        *t = t.clone().sanitized();
    }
    let mut foliage = FoliageComponent {
        types,
        cells: Default::default(),
        stream_distance: 900.0,
        revision: 0,
    };
    let field = match world.node(terrain).map(|n| &n.component) {
        Some(InstanceComponent::Terrain(t)) => t.field.clone(),
        _ => unreachable!("made above"),
    };
    let ground = ground(&field, options.max.y, options.min.y);
    for (kind, count, seed) in [(0u8, TREES, 11), (1, BUSHES, 12), (2, ROCKS, 13)] {
        let mut rows = Vec::with_capacity(count);
        let mut attempt = 0;
        while rows.len() < count {
            let more = foliage_scatter(
                kind,
                &foliage.types[kind as usize],
                Vec3::ZERO,
                HALF - 1.0,
                count - rows.len(),
                seed * 1000 + attempt,
                &ground,
                |_| true,
            );
            rows.extend(more);
            attempt += 1;
        }
        eprintln!(
            "{}: {} placements",
            foliage.types[kind as usize].name,
            rows.len()
        );
        foliage.add(rows);
    }
    eprintln!(
        "foliage: {} placements in {} cells",
        foliage.count(),
        foliage.cells.len()
    );
    let id = world.create_instance(ClassId::Foliage).expect("a Foliage");
    world.instances_mut().get_mut(id).expect("made").name = "Forest".to_owned();
    if let Some(node) = world.node_mut(id) {
        node.component = InstanceComponent::Foliage(Box::new(foliage));
    }
    assert!(world.set_instance_parent(id, Some(root)));

    let bytes = asterune_game_core::serialize::save_astx(world.instances())?;
    std::fs::write(&out, &bytes)?;
    eprintln!(
        "wrote {out}: {:.1} MiB in {:.1} s",
        bytes.len() as f64 / (1024.0 * 1024.0),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
