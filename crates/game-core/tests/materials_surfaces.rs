use asterune_game_core::World;
use asterune_game_core::WorldRef;
use asterune_game_core::instance::object::{Water, WaterForm};
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::place::{load_place, save_place};
use asterune_game_core::scripting::ScriptHost;
use asterune_game_protocol::{decode, encode};

fn run_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run(source, chunk).unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::scripting::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{chunk}: {errors:?}");
}

#[test]
fn surfaces_scriptable_saved_replicated() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surfaces").unwrap();
    run_checked(
        &host,
        r#"
        local materials = game:GetService("Materials")
        local paint = Instance.new("MaterialVariant")
        paint.Name = "CarPaint"
        paint.BaseMaterial = Enum.Material.GlossyPlastic
        paint.MaterialAsset = "modern"
        paint.MetersPerTile = 0.01
        paint.Metalness = 0.9
        paint.Roughness = -5
        paint.Clearcoat = 1
        paint.ClearcoatRoughness = 0.1
        paint.Anisotropy = 3
        paint.AnisotropyDirection = 450
        paint.Sheen = 0.25
        paint.SheenColor = Color.new(1, 0.5, 0.25)
        paint.SpecularTint = Color.new(0.5, 1, 1)
        paint.Transmission = 0.5
        paint.Thickness = 2
        paint.IOR = 9
        paint.Subsurface = 0.3
        paint.EmissiveColor = Color.new(0, 1, 0)
        paint.EmissiveStrength = 500
        paint.ParallaxDepth = 0.25
        paint.TilingBreak = 0.75
        paint.Parent = materials

        local part = Object.block({ Parent = world })
        local look = part:GetComponent(Renderable)
        look.MaterialVariant = "CarPaint"
        look.Surface = {
            ColorMap = "example://1",
            NormalMap = "example://2",
            Color = Color.new(0.5, 0.25, 1),
            Channels = { Sheen = 1 },
        }
        local surface = look.Surface
        surface.Channels.EmissiveStrength = 4
        look.Surface = surface
        assert(look.Surface.Channels.EmissiveStrength == 4 and look.Surface.Channels.Sheen == 1)
        assert(typeof(look.Surface.Channels.SpecularTint) == "Color")

        local sign = Object.decalProjector({ Position = Vector3.new(0, 2, 0), Parent = world })
        sign:GetComponent(Geometry).Size = Vector3.new(6, 3, 4)
        local decal = sign:GetComponent(DecalProjector)
        decal.Texture = "example://3"
        decal.NormalMap = "example://4"
        decal.SurfaceMap = "example://5"
        decal.Color = Color.new(1, 0, 0)
        decal.Transparency = 2
        decal.AngleFade = 0.25
        decal.SortOrder = 7

        local fog = Object.fogVolume({ Parent = world }):GetComponent(FogVolume)
        fog.Anisotropy = 5

        world:SetAttribute("reads", string.format("%s %g %g %g %s %g %g %s %d %g",
            paint.BaseMaterial.Name, paint.Roughness, paint.Anisotropy, paint.AnisotropyDirection,
            look.MaterialVariant, paint.IOR, look.Surface.Channels.Sheen, decal.Texture, decal.SortOrder, fog.Anisotropy))
        "#,
        "surfaces",
    );
    let reads = world
        .borrow()
        .instances()
        .iter()
        .find_map(|node| node.attributes.get("reads").cloned());
    assert!(
        format!("{reads:?}").contains("GlossyPlastic -1 1 90 CarPaint 3 1 example://3 7 0.9"),
        "the properties read back as written and clamped: {reads:?}"
    );

    fn check<'a>(components: impl Iterator<Item = &'a InstanceComponent>) {
        let (mut variants, mut surfaces, mut decals) = (0, 0, 0);
        for component in components {
            match component {
                InstanceComponent::MaterialVariant(variant) => {
                    assert_eq!(variant.base_material, 1);
                    assert_eq!(variant.material_asset, "modern");
                    assert_eq!(variant.metres_per_tile, 0.1, "clamped");
                    assert_eq!(variant.metalness, 0.9);
                    assert_eq!(variant.roughness, -1.0, "the material's own");
                    let c = variant.channels;
                    assert_eq!(c.clearcoat, 1.0);
                    assert_eq!(c.clearcoat_roughness, 0.1);
                    assert_eq!(c.anisotropy, 1.0, "clamped");
                    assert_eq!(c.anisotropy_direction, 90.0, "wrapped");
                    assert_eq!(c.sheen_color, [1.0, 0.5, 0.25]);
                    assert_eq!(c.specular_tint, [0.5, 1.0, 1.0]);
                    assert_eq!(c.transmission, 0.5);
                    assert_eq!(c.thickness, 2.0);
                    assert_eq!(c.ior, 3.0, "clamped");
                    assert_eq!(c.emissive_strength, 500.0);
                    assert_eq!(c.parallax_depth, 0.25);
                    assert_eq!(c.tiling_break, 0.75);
                    variants += 1;
                }
                InstanceComponent::Object(object)
                    if object
                        .renderable
                        .as_ref()
                        .is_some_and(|look| look.surface.is_some()) =>
                {
                    let look = object.renderable.as_ref().unwrap();
                    assert_eq!(look.material_variant.as_deref(), Some("CarPaint"));
                    let surface = look.surface.as_deref().unwrap();
                    assert_eq!(surface.color_map, "example://1");
                    assert_eq!(surface.normal_map, "example://2");
                    assert_eq!(surface.color, [0.5, 0.25, 1.0]);
                    assert_eq!(surface.channels.sheen, 1.0);
                    surfaces += 1;
                }
                InstanceComponent::Object(object) if object.decal_projector().is_some() => {
                    let decal = object.decal_projector().unwrap();
                    assert_eq!(object.size().to_array(), [6.0, 3.0, 4.0]);
                    assert_eq!(object.frame.position.to_array(), [0.0, 2.0, 0.0]);
                    assert_eq!(decal.texture, "example://3");
                    assert_eq!(decal.normal_map, "example://4");
                    assert_eq!(decal.surface_map, "example://5");
                    assert_eq!(decal.color, [1.0, 0.0, 0.0]);
                    assert_eq!(decal.transparency, 1.0, "clamped");
                    assert_eq!(decal.angle_fade, 0.25);
                    assert_eq!(decal.sort_order, 7);
                    decals += 1;
                }
                _ => {}
            }
        }
        assert_eq!((variants, surfaces, decals), (1, 1, 1));
    }
    check(
        world
            .borrow()
            .instances()
            .iter()
            .map(|node| &node.component),
    );

    let scene = world.borrow().scene_snapshot();
    assert_eq!(scene.material_variants.len(), 1);
    let mut replica =
        World::new_with_context(asterune_game_core::datamodel::RuntimeContext::Client);
    replica.instances_mut().use_client_ids();
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    for (_, batches) in publisher.pass(&world.borrow(), &[1]) {
        for batch in batches {
            let problems =
                replica.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
    replica.apply_scene_snapshot(&decode(&encode(&scene).unwrap()).unwrap(), &[]);
    check(replica.instances().iter().map(|node| &node.component));
    assert!(
        replica
            .instances()
            .iter()
            .any(|node| node.class == ClassId::MaterialVariant && node.name == "CarPaint"),
        "the variant keeps its name, which is how parts find it"
    );

    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(loaded.iter().map(|node| &node.component));
}

#[test]
fn water_component_is_scriptable_and_survives_saving() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "WaterLook").unwrap();
    run_checked(
        &host,
        r#"
        local course = Instance.new("Object", world)
        course:AddComponent(Curve)
        local river = Instance.new("Object", world)
        river.Name = "River"
        local water = river:AddComponent(Water)
        assert(water.Form == Enum.WaterForm.Lake, "a plain one is a lake")
        water.Form = Enum.WaterForm.River
        water.Curve = course
        water.Width = 14
        water.Depth = 2.5
        water.Speed = 3
        water.Color = Color.new(0, 0.2, 0.4)
        water.Transparency = 5
        assert(water.Transparency == 1, "held to its range")
        water.WaveSize = 0.2
        water.WaveDirection = Vector3.new(3, 0, -4)
        water.Refraction = -2
        assert(water.Refraction == 0, "held to its range")
        water.ScatterColor = Color.new(0, 1, 0.5)
        "#,
        "water",
    );

    let rivers = |arena: &asterune_game_core::instance::InstanceArena| {
        arena
            .iter()
            .filter(|node| node.name == "River")
            .map(|node| {
                let river = arena.object(node.id).and_then(|object| object.water());
                river.expect("it keeps its Water").clone()
            })
            .collect::<Vec<_>>()
    };
    let made = rivers(world.borrow().instances());
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].form, WaterForm::River);
    assert_eq!(
        (made[0].width, made[0].depth, made[0].speed),
        (14.0, 2.5, 3.0)
    );
    assert!(made[0].curve.is_some());
    assert_eq!(made[0].look.color, [0.0, 0.2, 0.4]);
    assert_eq!(made[0].look.wave_size, 0.2);
    assert_eq!(made[0].look.wave_direction, [3.0, 0.0, -4.0]);
    assert_eq!(made[0].look.scatter_color, [0.0, 1.0, 0.5]);

    let same = |found: Vec<Water>, how: &str| {
        assert_eq!(found.len(), 1, "{how}");
        let (found, made) = (&found[0], &made[0]);
        assert_eq!(found.look, made.look, "{how}");
        assert_eq!(found.form, made.form, "{how}");
        assert_eq!(
            (
                found.width,
                found.depth,
                found.speed,
                found.bank,
                found.reach
            ),
            (made.width, made.depth, made.speed, made.bank, made.reach),
            "{how}"
        );
        assert!(found.curve.is_some(), "{how}: still follows its curve");
    };
    let json = save_place(world.borrow().instances()).unwrap();
    same(rivers(&load_place(&json).unwrap()), "as a place");
    let astx = asterune_game_core::serialize::save_astx(world.borrow().instances()).unwrap();
    let arena = asterune_game_core::serialize::load_astx(&astx).unwrap();
    same(rivers(&arena), "as a binary place");
}
