use asterune_game_core::WorldRef;
use asterune_game_core::enums::{LIGHTING_STYLE_CLASSIC, LIGHTING_STYLE_REALISTIC};
use asterune_game_core::instance::ClassId;
use asterune_game_core::{ScriptHost, World};

fn run_showcase(source: &str, name: &str) -> WorldRef {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), name).unwrap();
    host.run(source, name).unwrap();
    world
}

fn assert_comparison_geometry(world: &World) {
    assert_eq!(world.drawables().count(), 43);
    let local_lights = world
        .visual_effects()
        .filter(|node| {
            matches!(
                node.class,
                ClassId::PointLight | ClassId::SpotLight | ClassId::SurfaceLight
            )
        })
        .count();
    assert_eq!(local_lights, 3);
    for index in 1..=17 {
        assert!(
            world
                .drawables()
                .any(|part| world.node(part.id).unwrap().name == format!("Material Sample {index}")),
            "missing paired source-material sample {index}"
        );
    }
}

#[test]
fn lighting_showcases_build_identical_scenes() {
    let legacy = run_showcase(
        include_str!("../../../tests/places/lighting-legacy-showcase.astra"),
        "lighting-legacy-showcase",
    );
    let future = run_showcase(
        include_str!("../../../tests/places/lighting-future-showcase.astra"),
        "lighting-future-showcase",
    );

    let legacy = legacy.borrow();
    let future = future.borrow();
    assert_comparison_geometry(&legacy);
    assert_comparison_geometry(&future);
    assert_eq!(legacy.lighting.style, LIGHTING_STYLE_CLASSIC);
    assert!(!legacy.lighting.is_realistic());
    assert_eq!(future.lighting.style, LIGHTING_STYLE_REALISTIC);
    assert!(future.lighting.is_realistic());
    assert_eq!(future.lighting.shadow_softness, 0.28);
    assert_eq!(future.lighting.environment_diffuse_scale, 0.65);
    assert!(future.lighting.prioritize_lighting_quality);
}
