use asterune_game_core::World;
use asterune_game_core::WorldRef;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceNode};
use asterune_game_core::place::{load_place, save_place};
use asterune_game_core::scripting::ScriptHost;

fn run(world: &WorldRef, source: &str) {
    let host = ScriptHost::new(world.clone(), "Vfx").unwrap();
    host.run(source, "vfx").unwrap();
    let errors = world
        .borrow()
        .instances()
        .iter()
        .find_map(|node| node.attributes.get("errors").cloned());
    let errors = format!("{errors:?}");
    assert!(
        errors.contains("String(\"\")"),
        "every property reads back as written: {errors}"
    );
}

const HARNESS: &str = r#"
    local failures = {}
    local function set(instance, name, value)
        local ok, message = pcall(function()
            instance[name] = value
        end)
        if not ok then
            table.insert(failures, instance.ClassName .. "." .. name .. " = " .. tostring(message))
        end
    end
    local function expect(instance, name, wanted)
        local ok, value = pcall(function()
            return instance[name]
        end)
        if not ok then
            table.insert(failures, instance.ClassName .. "." .. name .. " read: " .. tostring(value))
        elseif typeof(wanted) == "number" then
            if math.abs(value - wanted) > 1e-4 then
                table.insert(failures, instance.ClassName .. "." .. name .. " is " .. tostring(value) .. ", not " .. tostring(wanted))
            end
        elseif value ~= wanted then
            table.insert(failures, instance.ClassName .. "." .. name .. " is " .. tostring(value) .. ", not " .. tostring(wanted))
        end
    end
"#;

#[test]
fn particle_emitters_scriptable_and_saved() {
    let world = WorldRef::new(World::new());
    run(
        &world,
        &format!(
            "{HARNESS}{}",
            r#"
            local part = Object.block({ Parent = world })
            local emitter = Instance.new("ParticleEmitter", part)
            emitter.Name = "Sparks"
            local burst = Instance.new("ParticleEmitter", part)
            burst.Name = "Burst"

            expect(emitter, "Preset", Enum.ParticleEmitterPreset.Custom)
            expect(emitter, "Brightness", 1)
            expect(emitter, "CollisionMode", Enum.ParticleCollisionMode.Disabled)
            expect(emitter, "SubEmitter", nil)

            set(emitter, "Preset", Enum.ParticleEmitterPreset.Fire)
            set(emitter, "Brightness", 3)
            set(emitter, "LightInfluence", 0.5)
            set(emitter, "Orientation", Enum.ParticleOrientation.VelocityParallel)
            set(emitter, "FlipbookLayout", Enum.ParticleFlipbookLayout.Grid4x4)
            set(emitter, "FlipbookMode", Enum.ParticleFlipbookMode.PingPong)
            set(emitter, "FlipbookFramerate", NumberRange.new(10, 20))
            set(emitter, "FlipbookStartRandom", true)
            set(emitter, "CollisionMode", Enum.ParticleCollisionMode.Bounce)
            set(emitter, "Bounciness", 2)
            set(emitter, "CollisionFriction", 0.5)
            set(emitter, "SubEmitter", burst)
            set(emitter, "SubEmitterTrigger", Enum.ParticleSubEmitterTrigger.OnCollision)
            set(emitter, "SubEmitterCount", 8)
            set(emitter, "VolumetricEmission", 2)

            expect(emitter, "Preset", Enum.ParticleEmitterPreset.Fire)
            expect(emitter, "Brightness", 3)
            expect(emitter, "LightInfluence", 0.5)
            expect(emitter, "Orientation", Enum.ParticleOrientation.VelocityParallel)
            expect(emitter, "FlipbookLayout", Enum.ParticleFlipbookLayout.Grid4x4)
            expect(emitter, "FlipbookMode", Enum.ParticleFlipbookMode.PingPong)
            expect(emitter, "FlipbookStartRandom", true)
            expect(emitter, "CollisionMode", Enum.ParticleCollisionMode.Bounce)
            expect(emitter, "Bounciness", 1)
            expect(emitter, "CollisionFriction", 0.5)
            expect(emitter, "SubEmitter", burst)
            expect(emitter, "SubEmitterTrigger", Enum.ParticleSubEmitterTrigger.OnCollision)
            expect(emitter, "SubEmitterCount", 8)
            expect(emitter, "VolumetricEmission", 2)
            local framerate = emitter.FlipbookFramerate
            if framerate.Min ~= 10 or framerate.Max ~= 20 then
                table.insert(failures, "FlipbookFramerate is " .. tostring(framerate))
            end
            local ok, message = pcall(function()
                emitter:Emit(25)
                emitter:Emit()
                emitter:Clear()
            end)
            if not ok then
                table.insert(failures, "Emit/Clear: " .. tostring(message))
            end

            set(emitter, "Rate", 50)
            expect(emitter, "Rate", 50)
            set(emitter, "Enabled", false)
            expect(emitter, "Enabled", false)

            local attractor = part:AddComponent(ParticleAttractor)
            expect(attractor, "Enabled", true)
            expect(attractor, "Strength", 5)
            expect(attractor, "Radius", 3)
            expect(attractor, "Shape", Enum.ParticleAttractorShape.Sphere)
            set(attractor, "Enabled", false)
            set(attractor, "Strength", -5)
            set(attractor, "Radius", 20)
            set(attractor, "Attenuation", 2)
            set(attractor, "Directionality", 3)
            set(attractor, "Shape", Enum.ParticleAttractorShape.Box)
            expect(attractor, "Enabled", false)
            expect(attractor, "Strength", -5)
            expect(attractor, "Radius", 20)
            expect(attractor, "Attenuation", 2)
            expect(attractor, "Directionality", 1)
            expect(attractor, "Shape", Enum.ParticleAttractorShape.Box)

            local fog = Object.fogVolume({ Parent = world }):GetComponent(FogVolume)
            set(fog, "Shape", Enum.FogVolumeShape.Cylinder)
            expect(fog, "Shape", Enum.FogVolumeShape.Cylinder)
            local light = Instance.new("PointLight", part)
            set(light, "Brightness", 4)
            expect(light, "Brightness", 4)

            world:SetAttribute("errors", table.concat(failures, "\n"))
            "#
        ),
    );

    fn check<'a>(nodes: impl Iterator<Item = &'a InstanceNode>) {
        let (mut emitters, mut attractors) = (0, 0);
        let nodes: Vec<_> = nodes.collect();
        let burst = nodes
            .iter()
            .find(|node| node.name == "Burst")
            .map(|node| node.id);
        for node in &nodes {
            match &node.component {
                InstanceComponent::Particle(particle) if node.name == "Sparks" => {
                    assert_eq!(particle.preset, 1);
                    assert_eq!(particle.brightness, 3.0);
                    assert_eq!(particle.light_influence, 0.5);
                    assert_eq!(particle.orientation, 2);
                    assert_eq!(particle.flipbook_layout, 2);
                    assert_eq!(particle.flipbook_mode, 2);
                    assert_eq!(
                        (
                            particle.flipbook_framerate.min,
                            particle.flipbook_framerate.max
                        ),
                        (10.0, 20.0)
                    );
                    assert!(particle.flipbook_start_random);
                    assert_eq!(particle.collision_mode, 1);
                    assert_eq!(particle.bounciness, 1.0);
                    assert_eq!(particle.collision_friction, 0.5);
                    assert_eq!(particle.sub_emitter, burst, "the reference survives");
                    assert_eq!(particle.sub_emitter_trigger, 1);
                    assert_eq!(particle.sub_emitter_count, 8);
                    assert_eq!(particle.volumetric_emission, 2.0);
                    assert_eq!(
                        particle.emit_request,
                        25 + 16,
                        "Emit(n), then the default burst"
                    );
                    assert_eq!(particle.clear_request, 1);
                    emitters += 1;
                }
                InstanceComponent::Object(object) => {
                    let Some(attractor) = object.particle_attractor() else {
                        continue;
                    };
                    assert!(!attractor.enabled);
                    assert_eq!(attractor.strength, -5.0);
                    assert_eq!(attractor.radius, 20.0);
                    assert_eq!(attractor.attenuation, 2.0);
                    assert_eq!(attractor.directionality, 1.0);
                    assert_eq!(attractor.shape, 1);
                    attractors += 1;
                }
                _ => {}
            }
        }
        assert_eq!((emitters, attractors), (1, 1));
    }
    check(world.borrow().instances().iter());
    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(loaded.iter());
}

#[test]
fn beams_and_trails_are_scriptable_and_saved() {
    let world = WorldRef::new(World::new());
    run(
        &world,
        &format!(
            "{HARNESS}{}",
            r#"
            local part = Object.block({ Parent = world })
            local a0 = Instance.new("Object", part)
            local a1 = Instance.new("Object", part)
            local beam = Instance.new("Beam", part)
            beam.Attachment0 = a0
            beam.Attachment1 = a1
            expect(beam, "Segments", 10)
            expect(beam, "TextureMode", Enum.TextureMode.Stretch)
            expect(beam, "Brightness", 1)
            set(beam, "ColorSequence", ColorSequence.new(Color.new(1, 0, 0), Color.new(0, 0, 1)))
            set(beam, "TransparencySequence", NumberSequence.new(0, 1))
            set(beam, "CurveSize0", 3)
            set(beam, "CurveSize1", -2)
            set(beam, "Segments", 0)
            set(beam, "FaceCamera", true)
            set(beam, "TextureLength", 4)
            set(beam, "TextureMode", Enum.TextureMode.Wrap)
            set(beam, "TextureSpeed", -1.5)
            set(beam, "LightEmission", 0.75)
            set(beam, "LightInfluence", 0.25)
            set(beam, "Brightness", 6)
            set(beam, "ZOffset", 0.5)
            set(beam, "Width0", 2)
            expect(beam, "CurveSize0", 3)
            expect(beam, "CurveSize1", -2)
            expect(beam, "Segments", 1)
            expect(beam, "FaceCamera", true)
            expect(beam, "TextureLength", 4)
            expect(beam, "TextureMode", Enum.TextureMode.Wrap)
            expect(beam, "TextureSpeed", -1.5)
            expect(beam, "LightEmission", 0.75)
            expect(beam, "LightInfluence", 0.25)
            expect(beam, "Brightness", 6)
            expect(beam, "ZOffset", 0.5)
            expect(beam, "Width0", 2)
            if #beam.ColorSequence.Keypoints ~= 2 or #beam.TransparencySequence.Keypoints ~= 2 then
                table.insert(failures, "the beam's sequences did not keep their keypoints")
            end

            local trail = Instance.new("Trail", part)
            trail.Attachment0 = a0
            trail.Attachment1 = a1
            set(trail, "ColorSequence", ColorSequence.new(Color.new(0, 1, 0)))
            set(trail, "TransparencySequence", NumberSequence.new(0.2, 1))
            set(trail, "WidthScale", NumberSequence.new(1, 0))
            set(trail, "Texture", "example://7")
            set(trail, "TextureLength", 2)
            set(trail, "TextureMode", Enum.TextureMode.Static)
            set(trail, "LightEmission", 1)
            set(trail, "LightInfluence", 0)
            set(trail, "Brightness", 2.5)
            set(trail, "FaceCamera", true)
            set(trail, "MaxLength", 30)
            set(trail, "Lifetime", 0.5)
            expect(trail, "Texture", "example://7")
            expect(trail, "TextureLength", 2)
            expect(trail, "TextureMode", Enum.TextureMode.Static)
            expect(trail, "LightEmission", 1)
            expect(trail, "LightInfluence", 0)
            expect(trail, "Brightness", 2.5)
            expect(trail, "FaceCamera", true)
            expect(trail, "MaxLength", 30)
            expect(trail, "Lifetime", 0.5)
            if #trail.WidthScale.Keypoints ~= 2 then
                table.insert(failures, "the trail's width scale did not keep its keypoints")
            end

            world:SetAttribute("errors", table.concat(failures, "\n"))
            "#
        ),
    );

    fn check<'a>(components: impl Iterator<Item = &'a InstanceComponent>) {
        let (mut beams, mut trails) = (0, 0);
        for component in components {
            match component {
                InstanceComponent::Beam(beam) => {
                    assert_eq!(beam.color_sequence.len(), 2);
                    assert_eq!(beam.transparency_sequence.len(), 2);
                    assert_eq!((beam.curve_size0, beam.curve_size1), (3.0, -2.0));
                    assert_eq!(beam.segments, 1, "clamped");
                    assert!(beam.face_camera);
                    assert_eq!(beam.texture_length, 4.0);
                    assert_eq!(beam.texture_mode, 1);
                    assert_eq!(beam.texture_speed, -1.5);
                    assert_eq!(beam.light_emission, 0.75);
                    assert_eq!(beam.light_influence, 0.25);
                    assert_eq!(beam.brightness, 6.0);
                    assert_eq!(beam.z_offset, 0.5);
                    beams += 1;
                }
                InstanceComponent::Trail(trail) => {
                    assert_eq!(trail.color_sequence.len(), 2);
                    assert_eq!(trail.width_scale.len(), 2);
                    assert_eq!(trail.texture, "example://7");
                    assert_eq!(trail.texture_mode, 2);
                    assert_eq!(trail.light_emission, 1.0);
                    assert_eq!(trail.brightness, 2.5);
                    assert!(trail.face_camera);
                    assert_eq!(trail.max_length, 30.0);
                    trails += 1;
                }
                _ => {}
            }
        }
        assert_eq!((beams, trails), (1, 1));
    }
    check(
        world
            .borrow()
            .instances()
            .iter()
            .map(|node| &node.component),
    );
    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    check(loaded.iter().map(|node| &node.component));
}

#[test]
fn model_lod_scriptable_and_saved() {
    let world = WorldRef::new(World::new());
    run(
        &world,
        &format!(
            "{HARNESS}{}",
            r#"
            local model = Instance.new("Object", world)
            model.Name = "Tree"
            local lod = model:AddComponent(LodGroup)
            expect(lod, "Mode", Enum.ModelLevelOfDetail.Automatic)
            expect(lod, "VisibilityRange", 0)
            set(lod, "Mode", Enum.ModelLevelOfDetail.Impostor)
            set(lod, "VisibilityRange", 250)
            expect(lod, "Mode", Enum.ModelLevelOfDetail.Impostor)
            expect(lod, "VisibilityRange", 250)
            set(lod, "VisibilityRange", -5)
            expect(lod, "VisibilityRange", 0)
            set(lod, "VisibilityRange", 300)
            world:SetAttribute("errors", table.concat(failures, "\n"))
            "#
        ),
    );
    let json = save_place(world.borrow().instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    let model = loaded
        .iter()
        .find(|node| node.class == ClassId::Object && node.name == "Tree")
        .expect("the model is saved");
    let InstanceComponent::Object(model) = &model.component else {
        panic!("an Object's component");
    };
    let lod = model.lod_group().expect("its LodGroup is saved");
    assert_eq!(lod.mode, 2);
    assert_eq!(lod.visibility_range, 300.0);
}
