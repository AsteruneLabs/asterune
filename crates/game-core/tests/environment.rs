use asterune_game_core::World;
use asterune_game_core::WorldRef;
use asterune_game_core::instance::{
    ClassId, EnvironmentComponents, InstanceArena, InstanceComponent, PostEffectComponent,
};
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

fn lighting_of(arena: &InstanceArena) -> &EnvironmentComponents {
    let lighting = arena
        .iter()
        .find(|node| node.class == ClassId::Environment)
        .expect("Lighting");
    arena
        .environment_components(lighting.id)
        .expect("Lighting's components")
}

fn replicate(
    publisher: &mut asterune_game_core::world::instance_replica::InstancePublisher,
    server: &World,
    client: &mut World,
) {
    for (_, batches) in publisher.pass(server, &[1]) {
        for batch in batches {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
}

fn client() -> World {
    let mut client = World::new_with_context(asterune_game_core::datamodel::RuntimeContext::Client);
    client.instances_mut().use_client_ids();
    client
}

#[test]
fn sky_defaults_and_round_trip() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Sky").unwrap();
    run_checked(
        &host,
        r#"
        local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        assert(lighting:GetComponent(Sky) == nil, "a new place has no Sky")
        local sky = lighting:AddComponent(Sky)
        assert(lighting:HasComponent(Sky) and lighting:GetComponent(Sky) == sky)
        assert(sky.StarCount == 3000)
        assert(sky.CelestialBodiesShown == true)
        sky.StarCount = 9000
        assert(sky.StarCount == 5000, "kept to its range")
        sky.StarCount = -12
        assert(sky.StarCount == 0)
        sky.StarCount = 2400
        sky.SkyboxRt = "astassetid://sky-right"
        local refused = pcall(function() world.CurrentCamera:AddComponent(Sky) end)
        assert(not refused, "a Sky is Lighting's alone")
        "#,
        "sky",
    );

    let snapshot = world.borrow().sky_snapshot().unwrap();
    assert_eq!(snapshot.star_count, 2400);
    assert_eq!(snapshot.skybox_rt, "astassetid://sky-right");

    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    let sky = lighting_of(&loaded).sky().expect("the Sky is saved");
    assert_eq!(
        (sky.star_count, sky.skybox_rt.as_str()),
        (2400, "astassetid://sky-right")
    );
}

#[test]
fn physical_sky_properties_scriptable_saved_replicated() {
    let world = WorldRef::new(World::new());
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    let mut replica = client();
    replicate(&mut publisher, &world.borrow(), &mut replica);
    let host = ScriptHost::new(world.clone(), "Physical sky").unwrap();
    run_checked(
        &host,
        r#"
        local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        local sky = lighting:AddComponent(Sky, { SunAngularSize = 3 })
        sky.MoonAngularSize = 90
        sky.MoonPhase = 1.25
        sky.SkyBrightness = 1.5
        sky.TwilightGlow = 9
        -- A new place's Lighting has its air and clouds already.
        local atmosphere = lighting:GetComponent(Atmosphere) or lighting:AddComponent(Atmosphere)
        atmosphere.PlanetRadius = 3389
        atmosphere.RayleighScattering = 0.4
        atmosphere.MieScattering = 12
        atmosphere.OzoneAbsorption = 0
        local clouds = lighting:GetComponent(Clouds) or lighting:AddComponent(Clouds)
        clouds.Altitude = 7000
        clouds.Thickness = 10
        clouds.Detail = 0.3
        clouds.Seed = -42.7
        clouds.Scale = 40
        clouds.Variation = 0.8
        clouds.Evolution = 2.5
        assert(clouds.Seed == -43 and clouds.Scale == 10, "Seed rounds, Scale clamps")
        "#,
        "physical-sky",
    );

    fn check(components: &EnvironmentComponents) {
        let sky = components.sky().expect("a Sky");
        assert_eq!(sky.sun_angular_size, 3.0);
        assert_eq!(sky.moon_angular_size, 60.0, "clamped");
        assert_eq!(sky.moon_phase, 0.25, "a phase wraps");
        assert_eq!(sky.sky_brightness, 1.5);
        assert_eq!(sky.twilight_glow, 4.0, "clamped");
        let atmosphere = components.atmosphere().expect("an Atmosphere");
        assert_eq!(atmosphere.planet_radius, 3389.0);
        assert_eq!(atmosphere.rayleigh_scattering, 0.4);
        assert_eq!(atmosphere.mie_scattering, 12.0);
        assert_eq!(atmosphere.ozone_absorption, 0.0);
        let clouds = components.clouds().expect("Clouds");
        assert_eq!(clouds.altitude, 7000.0);
        assert_eq!(clouds.thickness, 56.0, "clamped");
        assert_eq!(clouds.detail, 0.3);
        assert_eq!(clouds.seed, -43);
        assert_eq!(clouds.scale, 10.0, "clamped");
        assert_eq!(clouds.variation, 0.8);
        assert_eq!(clouds.evolution, 2.5);
    }
    check(lighting_of(world.borrow().instances()));

    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(lighting_of(replica.instances()));

    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(lighting_of(&loaded));
}

#[test]
fn fog_scriptable_saved_replicated() {
    let world = WorldRef::new(World::new());
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    let mut replica = client();
    replicate(&mut publisher, &world.borrow(), &mut replica);
    let host = ScriptHost::new(world.clone(), "Fog").unwrap();
    run_checked(
        &host,
        r#"
        local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        local fog = lighting:AddComponent(Fog, { Density = 0.08 })
        fog.Color = Color.new(0.6, 0.7, 0.8)
        fog.Height = -3
        fog.HeightFalloff = 25
        fog.StartDistance = 4
        fog.Anisotropy = 2
        fog.Emission = Color.new(0, 0.1, 0)
        fog.EmissionBrightness = 2
        fog.SunScattering = 3
        fog.LightScattering = 100
        fog.AmbientScattering = 0.5
        fog.MultipleScattering = 0.8
        fog.Diffusion = 2
        fog.DiffusionSize = 0.25
        fog.Noise = 0.7
        fog.NoiseScale = 0
        fog.NoiseVelocity = Vector3.new(1, 0, -2)
        fog.Volumetric = false
        fog.VolumetricDistance = 120
        fog.Smoothing = 1
        assert(math.abs(fog.Anisotropy - 0.9) < 1e-6 and fog.Diffusion == 1 and fog.LightScattering == 16)
        assert(fog.NoiseVelocity == Vector3.new(1, 0, -2))
        local camera = world.CurrentCamera:AddComponent(Fog)
        assert(math.abs(camera.Density - 0.03) < 1e-6 and camera.Volumetric, "a new Fog has its defaults")
        local lamp = Object.block({ Parent = world })
        lamp:RemoveComponent(RigidBody)
        local light = Instance.new("PointLight", lamp)
        assert(light.VolumetricIntensity == 1)
        light.Volumetric = true
        light.VolumetricIntensity = 100
        assert(light.VolumetricIntensity == 64)
        light.VolumetricIntensity = 2.5
        "#,
        "fog",
    );

    fn check(components: &EnvironmentComponents) {
        let fog = components
            .post_effects()
            .find_map(|effect| match effect {
                PostEffectComponent::Fog(fog) => Some(fog),
                _ => None,
            })
            .expect("a Fog");
        assert_eq!(fog.density, 0.08);
        assert_eq!(fog.color, [0.6, 0.7, 0.8]);
        assert_eq!(fog.height, -3.0);
        assert_eq!(fog.height_falloff, 25.0);
        assert_eq!(fog.start_distance, 4.0);
        assert_eq!(fog.anisotropy, 0.9, "clamped");
        assert_eq!(fog.emission, [0.0, 0.1, 0.0]);
        assert_eq!(fog.emission_brightness, 2.0);
        assert_eq!(fog.sun_scattering, 3.0);
        assert_eq!(fog.light_scattering, 16.0, "clamped");
        assert_eq!(fog.ambient_scattering, 0.5);
        assert_eq!(fog.multiple_scattering, 0.8);
        assert_eq!(fog.diffusion, 1.0, "clamped");
        assert_eq!(fog.diffusion_size, 0.25);
        assert_eq!(fog.noise, 0.7);
        assert_eq!(fog.noise_scale, 0.1, "clamped");
        assert_eq!(fog.noise_velocity, [1.0, 0.0, -2.0]);
        assert!(!fog.volumetric);
        assert_eq!(fog.volumetric_distance, 120.0);
        assert_eq!(fog.smoothing, 0.98, "clamped");
    }
    fn light_check<'a>(components: impl Iterator<Item = &'a InstanceComponent>) {
        let intensities: Vec<f32> = components
            .filter_map(|component| match component {
                InstanceComponent::Light(light) if light.volumetric => {
                    Some(light.volumetric_intensity)
                }
                _ => None,
            })
            .collect();
        assert_eq!(intensities, [2.5]);
    }
    check(lighting_of(world.borrow().instances()));
    light_check(
        world
            .borrow()
            .instances()
            .iter()
            .map(|node| &node.component),
    );

    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(lighting_of(replica.instances()));
    let scene = decode::<asterune_game_protocol::SceneSnapshot>(
        &encode(&world.borrow().scene_snapshot()).unwrap(),
    )
    .unwrap();
    let lights: Vec<_> = scene
        .lights
        .iter()
        .map(|light| (light.volumetric, light.volumetric_intensity))
        .collect();
    assert_eq!(lights, [(true, 2.5)]);

    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(lighting_of(&loaded));
    light_check(loaded.iter().map(|node| &node.component));
}

#[test]
fn fog_volume_scriptable_saved_replicated() {
    let world = WorldRef::new(World::new());
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    let mut replica = client();
    replicate(&mut publisher, &world.borrow(), &mut replica);
    let host = ScriptHost::new(world.clone(), "Fog volume").unwrap();
    run_checked(
        &host,
        r#"
        local lamp = Object.block({ Parent = world })
        lamp:RemoveComponent(RigidBody)
        local light = Instance.new("SpotLight", lamp)
        light.Volumetric = true
        local room = Object.empty({ Name = "Room", Position = Vector3.new(1, 0, 0), Parent = world })
        local mist = Object.empty({ Parent = room, Geometry { Size = Vector3.new(40, 10, 30) } })
        local fog = mist:AddComponent(FogVolume)
        mist.LocalPosition = Vector3.new(4, 6, 7)
        fog.Shape = Enum.FogVolumeShape.Ellipsoid
        fog.Density = 0.8
        fog.Albedo = Color.new(0.5, 0.6, 0.7)
        fog.Emission = Color.new(1, 0.2, 0)
        fog.EmissionBrightness = 3
        fog.HeightFalloff = 12
        fog.EdgeFade = 4
        fog.Anisotropy = 2
        fog.Enabled = false
        "#,
        "fog-volume",
    );

    fn check(arena: &InstanceArena, room_x: f32) {
        let (id, object) = arena
            .iter()
            .find_map(|node| {
                let object = arena.object(node.id)?;
                object.fog_volume().is_some().then_some((node.id, object))
            })
            .expect("the fog");
        let fog = object.fog_volume().unwrap();
        assert_eq!(fog.shape, 1);
        assert_eq!(fog.density, 0.8);
        assert_eq!(fog.albedo, [0.5, 0.6, 0.7]);
        assert_eq!(fog.emission, [1.0, 0.2, 0.0]);
        assert_eq!(fog.emission_brightness, 3.0);
        assert_eq!(fog.height_falloff, 12.0);
        assert_eq!(fog.edge_fade, 1.0, "clamped");
        assert_eq!(fog.anisotropy, 0.9, "clamped");
        assert!(!fog.enabled);
        let region = arena.region(id).unwrap();
        assert_eq!(region.size.to_array(), [40.0, 10.0, 30.0]);
        assert_eq!(region.position.to_array(), [room_x + 4.0, 6.0, 7.0]);
        assert!(
            arena
                .iter()
                .any(|node| matches!(&node.component, InstanceComponent::Light(l) if l.volumetric))
        );
    }
    check(world.borrow().instances(), 1.0);
    replicate(&mut publisher, &world.borrow(), &mut replica);
    let scene = world.borrow().scene_snapshot();
    replica.apply_scene_snapshot(&decode(&encode(&scene).unwrap()).unwrap(), &[]);
    check(replica.instances(), 1.0);
    let json = save_place(world.borrow().instances()).unwrap();
    check(&load_place(&json).unwrap(), 1.0);

    run_checked(
        &host,
        "world.Room.Position = Vector3.new(21, 0, 0)",
        "move the room",
    );
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), 21.0);
}

#[test]
fn volume_and_effects_scriptable_saved_replicated() {
    use asterune_game_core::instance::PostEffectComponent as Effect;
    let world = WorldRef::new(World::new());
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    let mut replica = client();
    replicate(&mut publisher, &world.borrow(), &mut replica);
    let host = ScriptHost::new(world.clone(), "Volume").unwrap();
    run_checked(
        &host,
        r#"
        local bare = Object.empty({ Parent = world })
        local ok, why = pcall(bare.AddComponent, bare, Bloom)
        assert(not ok and tostring(why):find("needs a Volume"), tostring(why))
        local cave = Object.empty({
            Name = "Cave",
            Position = Vector3.new(4, 0, 0),
            Parent = world,
            Geometry { Size = Vector3.new(10, 6, 8) },
            Volume { Weight = 4, Priority = 3, BlendDistance = 1, Shape = Enum.VolumeShape.Ellipsoid },
        })
        cave:GetComponent(Volume).Reverb = Enum.ReverbType.Cave
        cave:AddComponent(Atmosphere, { Density = 0.75 })
        local bloom = cave:AddComponent(Bloom)
        bloom.Intensity = 2.5
        assert(cave:GetComponent(Bloom).Intensity == 2.5 and cave:GetComponent(Atmosphere).Density == 0.75)
        assert(not pcall(cave.AddComponent, cave, Sky), "a Sky is the Environment's")
        assert(not pcall(cave.RemoveComponent, cave, Volume), "the Bloom needs it")
        "#,
        "volume",
    );

    fn check(arena: &InstanceArena, bloom: Option<f32>) {
        let id = arena.iter().find(|node| node.name == "Cave").unwrap().id;
        let object = arena.object(id).unwrap();
        let volume = object.volume().unwrap();
        assert_eq!((volume.weight, volume.priority), (1.0, 3), "clamped");
        assert_eq!((volume.blend_distance, volume.shape), (1.0, 1));
        assert_eq!(volume.reverb, 9, "Cave");
        let carried = object.environment().unwrap();
        assert_eq!(carried.atmosphere().map(|air| air.density), Some(0.75));
        let intensity = carried.post_effects().find_map(|effect| match effect {
            Effect::Bloom { intensity, .. } => Some(*intensity),
            _ => None,
        });
        assert_eq!(intensity, bloom);
    }
    check(world.borrow().instances(), Some(2.5));
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), Some(2.5));
    let json = save_place(world.borrow().instances()).unwrap();
    check(&load_place(&json).unwrap(), Some(2.5));

    run_checked(
        &host,
        "world.Cave:GetComponent(Bloom).Intensity = 1.5",
        "dim it",
    );
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), Some(1.5));
    run_checked(&host, "world.Cave:RemoveComponent(Bloom)", "take it off");
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), None);
    run_checked(
        &host,
        "world.Cave:RemoveComponent(Atmosphere) world.Cave:RemoveComponent(Volume) \
         assert(not world.Cave:HasComponent(Volume))",
        "take the rest off",
    );
}

#[test]
fn post_effects_scriptable_and_saved() {
    use asterune_game_core::instance::PostEffectComponent as Effect;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Post stack").unwrap();
    run_checked(
        &host,
        r#"
        local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        local grading = lighting:AddComponent(ColorGrading, {
            ShadowsTint = Color.new(0.4, 0.5, 0.6),
            Temperature = 500,
            Tint = 0.25,
            LookupTable = "example://look",
            LookupStrength = 0.5,
        })
        assert(grading.Temperature == 1000, "clamped")
        local vignette = world.CurrentCamera:AddComponent(Vignette)
        vignette.Intensity = 2
        vignette.Size = 0.3
        vignette.Smoothness = 0.9
        vignette.Color = Color.new(0.1, 0, 0)
        lighting:AddComponent(ChromaticAberration, { Intensity = 0.7 })
        lighting:AddComponent(LensDistortion, { Intensity = -3, Zoom = 1.2 })
        local grain = lighting:AddComponent(FilmGrain)
        grain.Size = 10
        grain.Enabled = false
        lighting:AddComponent(MotionBlur, { Intensity = 0.25 })
        lighting:AddComponent(Bloom, { EnergyConserving = true })
        local again = pcall(function() lighting:AddComponent(Bloom) end)
        assert(not again, "one Bloom on Lighting")
        "#,
        "post-stack",
    );

    fn check(effects: Vec<&Effect>) {
        let mut seen = 0;
        for effect in effects {
            seen += 1;
            match effect {
                Effect::ColorGrading {
                    shadows_tint,
                    temperature,
                    tint,
                    lookup_table,
                    lookup_strength,
                    ..
                } => {
                    assert_eq!(*shadows_tint, [0.4, 0.5, 0.6]);
                    assert_eq!(*temperature, 1000.0, "clamped");
                    assert_eq!(*tint, 0.25);
                    assert_eq!(lookup_table, "example://look");
                    assert_eq!(*lookup_strength, 0.5);
                }
                Effect::Vignette {
                    intensity,
                    size,
                    smoothness,
                    color,
                    ..
                } => {
                    assert_eq!((*intensity, *size, *smoothness), (1.0, 0.3, 0.9));
                    assert_eq!(*color, [0.1, 0.0, 0.0]);
                }
                Effect::ChromaticAberration { intensity, .. } => assert_eq!(*intensity, 0.7),
                Effect::LensDistortion {
                    intensity, zoom, ..
                } => assert_eq!((*intensity, *zoom), (-1.0, 1.2)),
                Effect::FilmGrain { size, enabled, .. } => {
                    assert_eq!(*size, 4.0, "clamped");
                    assert!(!enabled);
                }
                Effect::MotionBlur { intensity, .. } => assert_eq!(*intensity, 0.25),
                Effect::Bloom {
                    energy_conserving, ..
                } => assert!(energy_conserving),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(seen, 7);
    }
    check(world.borrow().post_effects().iter().collect());
    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    let mut saved: Vec<&Effect> = lighting_of(&loaded).post_effects().collect();
    let camera = loaded
        .iter()
        .find(|node| node.class == ClassId::Camera)
        .expect("the World's camera");
    saved.extend(
        loaded
            .environment_components(camera.id)
            .expect("its components")
            .post_effects(),
    );
    check(saved);
}

#[test]
fn probes_scriptable_saved_replicated() {
    use asterune_game_core::baked_lighting::{BAKE_STATE_BAKED, set_object_bake};
    use asterune_game_core::instance::object::ComponentKind;

    let world = WorldRef::new(World::new());
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    let mut replica = client();
    let host = ScriptHost::new(world.clone(), "Light probes").unwrap();
    run_checked(
        &host,
        r#"
        local room = Object.empty({
            Name = "Room",
            Position = Vector3.new(1, 6, -2),
            Parent = world,
            Geometry { Size = Vector3.new(30, 12, 24) },
        })
        local probe = room:AddComponent(ReflectionProbe)
        probe.BlendDistance = 3
        probe.Intensity = 40
        probe.ParallaxCorrection = false
        probe.UpdateMode = Enum.ReflectionProbeUpdateMode.Always
        local volume = room:AddComponent(LightProbeVolume)
        volume.ProbeSpacing = 0.1
        volume.Intensity = 1.5
        volume.BlendDistance = -2
        volume.Enabled = false
        assert(probe.BlendDistance == 3 and volume.BlendDistance == 0)
        assert(volume.ProbeSpacing == 0.125 and probe.ParallaxCorrection == false)
        assert(probe.UpdateMode.Name == "Always")
        assert(probe.BakeState == Enum.BakeState.NotBaked)
        assert(not pcall(function() probe.BakeState = Enum.BakeState.Baked end), "read-only")
        volume:Bake()
        volume:Bake()
        probe:Bake()
        "#,
        "light-probes",
    );
    {
        let mut world = world.borrow_mut();
        let room = world
            .instances()
            .iter()
            .find(|node| node.name == "Room")
            .unwrap()
            .id;
        world
            .instances_mut()
            .edit_builtin(room, ComponentKind::LightProbeVolume, |object| {
                set_object_bake(
                    object,
                    ComponentKind::LightProbeVolume,
                    "asset://BakedLighting/Lab/0a.astbake".to_owned(),
                )
            });
        world.set_bake_state((room, ComponentKind::LightProbeVolume), BAKE_STATE_BAKED);
    }
    run_checked(
        &host,
        "assert(world.Room:GetComponent(LightProbeVolume).BakeState == Enum.BakeState.Baked)
         assert(world.Room:GetComponent(ReflectionProbe).BakeState == Enum.BakeState.NotBaked)",
        "states apart",
    );

    #[track_caller]
    fn check(arena: &InstanceArena, requests: (u32, u32)) {
        let (id, object) = arena
            .iter()
            .find_map(|node| Some((node.id, arena.object(node.id)?)))
            .expect("the room");
        let probe = object.reflection_probe().expect("its reflection probe");
        assert_eq!(probe.blend_distance, 3.0);
        assert_eq!(probe.intensity, 16.0, "clamped");
        assert!(!probe.parallax_correction);
        assert_eq!(probe.update_mode, 3);
        assert_eq!(probe.baked_lighting, "", "the volume's bake is not its");
        let volume = object.light_probe_volume().expect("its probe volume");
        assert_eq!(volume.probe_spacing, 0.125, "clamped");
        assert_eq!(volume.intensity, 1.5);
        assert_eq!(volume.blend_distance, 0.0, "clamped");
        assert!(!volume.enabled);
        assert_eq!(
            volume.baked_lighting,
            "asset://BakedLighting/Lab/0a.astbake"
        );
        let asked = (volume.bake_request, probe.bake_request);
        assert!(asked == requests, "asked {asked:?}, not {requests:?}");
        let region = arena.region(id).unwrap();
        assert_eq!(region.size.to_array(), [30.0, 12.0, 24.0]);
        assert_eq!(region.position.to_array(), [1.0, 6.0, -2.0]);
    }
    check(world.borrow().instances(), (2, 1));
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), (2, 1));
    let json = save_place(world.borrow().instances()).unwrap();
    assert!(!json.contains("BakeRequest"), "a request is never saved");
    check(&load_place(&json).unwrap(), (0, 0));

    run_checked(
        &host,
        "world.Room:GetComponent(ReflectionProbe):Bake()",
        "bake again",
    );
    replicate(&mut publisher, &world.borrow(), &mut replica);
    check(replica.instances(), (2, 2));
}

#[test]
fn light_contact_shadows_cookie_and_profile() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Light textures").unwrap();
    host.run(
        r#"
        local lamp = Object.block({ Parent = world })
        lamp:RemoveComponent(RigidBody)
        local light = Instance.new("SpotLight", lamp)
        light.ContactShadows = true
        light.Texture = "astasset://cookies/window"
        light.IesProfile = "astasset://ies/downlight"
        world:SetAttribute("reads", light.Texture .. " " .. light.IesProfile)
        "#,
        "light-textures",
    )
    .unwrap();
    let reads = world
        .borrow()
        .instances()
        .iter()
        .find_map(|node| node.attributes.get("reads").cloned());
    assert!(
        format!("{reads:?}").contains("astasset://cookies/window astasset://ies/downlight"),
        "{reads:?}"
    );
    fn check<'a>(components: impl Iterator<Item = &'a InstanceComponent>) {
        let light = components
            .filter_map(|component| match component {
                InstanceComponent::Light(light) => Some(light),
                _ => None,
            })
            .next()
            .expect("the light");
        assert!(light.contact_shadows);
        assert_eq!(light.texture, "astasset://cookies/window");
        assert_eq!(light.ies_profile, "astasset://ies/downlight");
    }
    check(
        world
            .borrow()
            .instances()
            .iter()
            .map(|node| &node.component),
    );
    let scene = world.borrow().scene_snapshot();
    let light = &decode::<asterune_game_protocol::SceneSnapshot>(&encode(&scene).unwrap())
        .unwrap()
        .lights[0];
    assert!(light.contact_shadows);
    assert_eq!(light.ies_profile, "astasset://ies/downlight");
    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(loaded.iter().map(|node| &node.component));
}
