use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::tests::{host, run_checked};
use crate::{place, serialize};

#[test]
fn camera_removal_selects_fallback() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local default = world.CurrentCamera
        local security = Instance.new("Camera")
        security.Name = "Security"
        world.CurrentCamera = security
        assert(world.CurrentCamera == security, "the setter sticks")
        assert(security.Parent == world, "an unparented camera goes in the World")
        local changed = 0
        world:GetPropertyChangedSignal("CurrentCamera"):Connect(function() changed += 1 end)
        world.CurrentCamera = nil
        task.wait()
        assert(changed == 1, "CurrentCamera announces a change")
        assert(world.CurrentCamera ~= security, "nil goes back to the World's camera")
        world.CurrentCamera = security
        security:Destroy()
        assert(world.CurrentCamera ~= nil and world.CurrentCamera ~= security,
            "a destroyed camera is not looked through")
        assert(not pcall(function() world.CurrentCamera = world end))
        _G.default = default
        "#,
        "current-camera",
    );
    let world = world.borrow();
    assert!(world.current_camera().is_some());
}

#[test]
fn render_reads_active_camera_frame() {
    let world = crate::WorldRef::new(crate::world::World::new());
    let host = crate::ScriptHost::new_client(world.clone(), "Test").unwrap();
    host.allow_local_scripts();
    run_checked(
        &host,
        r#"
        local Time = game:GetService("Time")
        local rig = Instance.new("Object")
        rig:AddComponent(CameraRig, { BlendTime = 0 })
        rig.Parent = world
        local at = 0
        Time.Update:Connect(function()
            at += 1
            rig.Position = Vector3.new(at, 0, 0)
        end)
        Time.Render:Connect(function()
            _G.seen = world.CurrentCamera.Transform.Position.X
        end)
        "#,
        "walking-rig",
    );
    for frame in 1..=5 {
        host.step(1.0 / 60.0);
        let drawn = {
            let world = world.borrow();
            let camera = world.current_camera().unwrap();
            let InstanceComponent::Camera(camera) = &world.node(camera).unwrap().component else {
                panic!("not a camera")
            };
            camera.position.x
        };
        assert_eq!(drawn, frame as f32);
        run_checked(
            &host,
            &format!("assert(_G.seen == {frame}, tostring(_G.seen))"),
            "seen",
        );
    }
}

#[test]
fn camera_projects_perspective_orthographic_and_custom() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local camera = Instance.new("Camera", world)
        camera.Transform = Transform.new(0, 0, 10)
        local size = camera.ViewportSize
        local at, visible = camera:WorldToViewportPoint(Vector3.new(0, 0, 0))
        assert(visible and math.abs(at.X - size.X / 2) < 0.01 and math.abs(at.Y - size.Y / 2) < 0.01, tostring(at))
        assert(math.abs(at.Z - 10) < 1e-4, "depth in metres")
        local _, behind = camera:WorldToViewportPoint(Vector3.new(0, 0, 20))
        assert(not behind, "behind the camera is not on screen")
        local ray = camera:ViewportPointToRay(size.X / 2, size.Y / 2)
        assert(ray.Origin == Vector3.new(0, 0, 10) and (ray.Direction - Vector3.new(0, 0, -1)).Magnitude < 1e-4)

        -- Orthographic: 20 m tall; a point 5 up sits a quarter from the top.
        camera.ProjectionType = Enum.CameraProjection.Orthographic
        camera.OrthographicSize = 20
        local up = camera:WorldToViewportPoint(Vector3.new(0, 5, -50))
        assert(math.abs(up.Y - size.Y * 0.25) < 0.5, tostring(up))
        local side = camera:ViewportPointToRay(0, size.Y / 2)
        assert((side.Direction - Vector3.new(0, 0, -1)).Magnitude < 1e-4, "orthographic rays are parallel")
        assert(side.Origin.X < -10, "and start across the view: " .. tostring(side.Origin))

        camera.NearClip = 0.5
        local near = camera:ViewportPointToRay(size.X / 2, size.Y / 2)
        assert(math.abs(near.Origin.Z - 9.5) < 1e-3, tostring(near.Origin))
        camera.CullingMask = 6
        assert(camera.NearClip == 0.5 and camera.CullingMask == 6)
        assert(not pcall(function() camera.NearClip = -1 end))

        -- A script's own projection.
        local identity = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 }
        camera:SetProjectionMatrix(identity)
        local matrix = camera:GetProjectionMatrix()
        assert(#matrix == 16 and matrix[1] == 1 and matrix[2] == 0)
        camera:SetProjectionMatrix(nil)
        assert(camera:GetProjectionMatrix()[1] ~= 1)
        assert(not pcall(function() camera:SetProjectionMatrix({ 1, 2 }) end))

        local part = Object.block({ Parent = world })
        assert(part:GetComponent(Renderable).VisibilityMask == 1)
        part:GetComponent(Renderable).VisibilityMask = 4
        _G.camera = camera
        "#,
        "projection",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let camera = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Camera(camera) if camera.culling_mask == 6 => Some(camera.clone()),
            _ => None,
        })
        .expect("the camera's settings are saved");
    assert_eq!(camera.projection_type, 1);
    assert_eq!(camera.orthographic_size, 20.0);
    assert_eq!(camera.near_clip, 0.5);
    let binary =
        serialize::load_binary(&serialize::save_binary(world.borrow().instances())).unwrap();
    assert!(binary.iter().any(
        |node| matches!(&node.component, InstanceComponent::Object(object) if object.renderable.as_ref().is_some_and(|renderable| renderable.visibility_mask == 4))
    ));
}

#[test]
fn scene_frame_renders_live_camera_view() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local monitor = Instance.new("Camera", world)
        monitor.Transform = Transform.new(0, 50, 0) * Transform.Angles(-math.pi / 2, 0, 0)
        monitor.ProjectionType = Enum.CameraProjection.Orthographic
        monitor.OrthographicSize = 200
        local gui = Instance.new("ScreenGui", world)
        local minimap = Instance.new("SceneFrame", gui)
        assert(minimap.ShowsWorld == false)
        minimap.ShowsWorld = true
        minimap.CurrentCamera = monitor
        assert(minimap.ShowsWorld and minimap.CurrentCamera == monitor)
        "#,
        "minimap",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(loaded.iter().any(|node| matches!(
        &node.component,
        InstanceComponent::GuiObject(gui) if gui.scene.as_ref().is_some_and(|scene| scene.shows_world)
    )));
}

#[test]
fn shader_effects_hold_source_parameters_and_order() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local Lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        local grey = Instance.new("ShaderEffect", Lighting)
        grey.Source = [[
fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> {
    let grey = dot(color.rgb, vec3<f32>(0.299, 0.587, 0.114));
    return vec4<f32>(mix(color.rgb, vec3<f32>(grey), param(0u).x), color.a);
}
]]
        grey:SetParameter(0, 0.75)
        grey.Priority = 5
        local tint = Instance.new("ShaderEffect", world.CurrentCamera)
        tint:SetParameter(1, Color.new(1, 0.5, 0))
        local r, g, b, a = tint:GetParameter(1)
        assert(r == 1 and g == 0.5 and b == 0 and a == 1)
        assert(grey:GetParameter(0) == 0.75)
        assert(grey.CompileError == nil and grey.Compiled == false, "not compiled until a host draws it")
        assert(not pcall(function() grey:SetParameter(16, 1) end))
        local off = Instance.new("ShaderEffect", Lighting)
        off.Enabled = false
        "#,
        "effects",
    );
    let world = world.borrow();
    let camera = world.current_camera();
    let effects = world.shader_effects(camera);
    assert_eq!(effects.len(), 2, "the disabled one does not run");
    assert_eq!(effects[0].priority, 0, "lowest priority first");
    assert_eq!(effects[1].params[0][0], 0.75);
    let saved = place::save_place(world.instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(loaded.iter().any(|node| matches!(&node.component, InstanceComponent::ShaderEffect(effect) if effect.priority == 5)));
}

#[test]
fn material_variants_carry_surface_shader_and_parameters() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local variant = Instance.new("MaterialVariant")
        variant.Name = "Pulse"
        variant.BaseMaterial = Enum.Material.Plastic
        variant.SurfaceShader = [[
fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {
    var out = base;
    out.emission = param(0u).x * (0.5 + 0.5 * sin(time()));
    return out;
}
]]
        variant:SetShaderParameter(0, 2)
        variant:SetShaderParameter(3, Color.new(1, 0, 0))
        local r, g, b, a = variant:GetShaderParameter(3)
        assert(r == 1 and g == 0 and b == 0 and a == 1)
        assert(variant:GetShaderParameter(7) == 0)
        assert(not pcall(function() variant:SetShaderParameter(8, 1) end))
        assert(variant.SurfaceShaderError == nil, "not compiled until a host draws it")
        variant.Parent = game:GetService("Materials")
        "#,
        "materials",
    );
    let world = world.borrow();
    let variant = world
        .instances()
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::MaterialVariant(variant) => Some(variant.clone()),
            _ => None,
        })
        .expect("the variant");
    assert!(variant.surface_shader.contains("fn surface"));
    assert_eq!(variant.shader_params.len(), 4);
    assert_eq!(variant.shader_params[0][0], 2.0);
    let saved = place::save_place(world.instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(loaded.iter().any(|node| matches!(&node.component,
        InstanceComponent::MaterialVariant(loaded)
            if loaded.surface_shader == variant.surface_shader && loaded.shader_params == variant.shader_params)));
    let snapshot = world.scene_snapshot();
    assert!(
        snapshot
            .material_variants
            .iter()
            .any(|variant| variant.shader_params.len() == 4)
    );
}

#[test]
fn particle_emitters_accept_seeds_collisions_and_operators() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Parent = world
        local emitter = Instance.new("ParticleEmitter")
        emitter.Seed = 1234
        emitter.WorldCollision = true
        emitter.CollisionMode = Enum.ParticleCollisionMode.Bounce
        emitter.EmitFromSurface = true
        emitter.Operator = [[
fn operate(particle: ParticleState) -> ParticleState {
    var out = particle;
    out.velocity += vec3<f32>(0.0, param(0u).x, 0.0) * particle.dt;
    return out;
}
]]
        emitter:SetOperatorParameter(0, 9.5)
        assert(emitter:GetOperatorParameter(0) == 9.5)
        assert(not pcall(function() emitter:SetOperatorParameter(4, 1) end))
        assert(emitter.Seed == 1234 and emitter.WorldCollision and emitter.EmitFromSurface)
        assert(emitter.OperatorError == nil)
        emitter.Parent = part
        local clouds = world.Environment or Instance.new("Environment", world):AddComponent(Clouds)
        clouds.Seed = 7
        assert(clouds.Seed == 7, "Clouds keep their own Seed")
        "#,
        "particles",
    );
    let world = world.borrow();
    let particle = world
        .instances()
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Particle(particle) => Some(particle.clone()),
            _ => None,
        })
        .expect("the emitter");
    assert_eq!(particle.seed, 1234);
    assert_eq!(particle.operator_params, vec![[9.5, 0.0, 0.0, 0.0]]);
    let saved = place::save_place(world.instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(loaded.iter().any(|node| matches!(&node.component,
        InstanceComponent::Particle(loaded)
            if loaded.seed == 1234 && loaded.world_collision && loaded.emit_from_surface
                && loaded.operator == particle.operator && loaded.operator_params == particle.operator_params)));
}

#[test]
fn shader_and_operator_parameters_survive_astx_round_trip() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local variant = Instance.new("MaterialVariant")
        variant.Name = "Glow"
        variant:SetShaderParameter(2, Vector3.new(1, 2, 3))
        variant.Parent = game:GetService("Materials")
        local effect = Instance.new("ShaderEffect", (world.Environment or Instance.new("Environment", world)))
        effect:SetParameter(1, 0.5)
        local emitter = Instance.new("ParticleEmitter", Object.block({ Parent = world }))
        emitter:SetOperatorParameter(3, 7)
        "#,
        "parameters",
    );
    let bytes = serialize::save_astx(world.borrow().instances()).unwrap();
    let loaded = serialize::load_astx(&bytes).unwrap();
    let mut seen = 0;
    for node in loaded.iter() {
        match &node.component {
            InstanceComponent::MaterialVariant(variant) => {
                assert_eq!(variant.shader_params.get(2), Some(&[1.0, 2.0, 3.0, 0.0]));
                seen += 1;
            }
            InstanceComponent::ShaderEffect(effect) => {
                assert_eq!(effect.params.get(1).map(|row| row[0]), Some(0.5));
                seen += 1;
            }
            InstanceComponent::Particle(particle) => {
                assert_eq!(particle.operator_params.get(3).map(|row| row[0]), Some(7.0));
                seen += 1;
            }
            _ => {}
        }
    }
    assert_eq!(seen, 3, "the variant, the effect and the emitter came back");
}

#[test]
fn variants_and_emitters_reference_shared_shaders() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local Materials = game:GetService("Materials")
        local glow = Instance.new("SurfaceShader")
        glow.Name = "Glow"
        assert(string.find(glow.Source, "fn surface"), "a new SurfaceShader starts from the template")
        glow.Source = [[
fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {
    var out = base;
    out.emission = param(0u).x;
    return out;
}
]]
        glow.Parent = Materials
        assert(glow.CompileError == nil and glow.Compiled == false, "not compiled until a host draws it")

        local a = Instance.new("MaterialVariant")
        a.Name = "A"
        a.Shader = glow
        a.Parent = Materials
        local b = Instance.new("MaterialVariant")
        b.Name = "B"
        b.SurfaceShader = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput { return base; }"
        b.Parent = Materials
        assert(a.Shader == glow and b.Shader == nil)
        assert(not pcall(function() a.Shader = b end), "a variant's Shader is a SurfaceShader")

        local swirl = Instance.new("ParticleOperator", game:GetService("Shared"))
        assert(string.find(swirl.Source, "fn operate"))
        local part = Object.block({ Parent = world })
        local emitter = Instance.new("ParticleEmitter", part)
        emitter.Shader = swirl
        assert(emitter.Shader == swirl)
        assert(not pcall(function() emitter.Shader = glow end), "an emitter's Shader is a ParticleOperator")
        emitter.Shader = nil
        assert(emitter.Shader == nil)
        emitter.Shader = swirl
        swirl.Source = "fn operate(particle: ParticleState) -> ParticleState { return particle; }"
        "#,
        "shared_shaders",
    );
    let world = world.borrow();
    let arena = world.instances();
    let variant = |name: &str| {
        arena
            .iter()
            .find_map(|node| match &node.component {
                InstanceComponent::MaterialVariant(variant) if node.name == name => {
                    Some(variant.clone())
                }
                _ => None,
            })
            .expect("the variant")
    };
    assert!(variant("A").effective_shader(arena).contains("param(0u).x"));
    assert!(variant("B").effective_shader(arena).contains("return base"));
    let emitter = arena
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Particle(particle) => Some(particle.clone()),
            _ => None,
        })
        .expect("the emitter");
    assert!(
        emitter
            .effective_operator(arena)
            .contains("return particle")
    );

    let snapshot = world.scene_snapshot();
    let sent = snapshot
        .material_variants
        .iter()
        .find(|variant| variant.name == "A")
        .expect("A is sent");
    assert!(
        sent.surface_shader.contains("param(0u).x"),
        "clients get the shader the variant points at"
    );

    let saved = place::save_place(arena).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let glow = loaded
        .iter()
        .find(|node| node.class == ClassId::SurfaceShader)
        .expect("the SurfaceShader is saved");
    assert!(loaded.iter().any(|node| matches!(&node.component,
        InstanceComponent::MaterialVariant(variant) if variant.shader == Some(glow.id))));
}

#[test]
fn astra_rigs_drive_camera_through_brain() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local target = Instance.new("Object")
        target.Name = "Target"
        target.Position = Vector3.new(0, 0, 0)
        target.Parent = world
        local rig = Instance.new("Object")
        rig.Name = "Overview"
        rig.Parent = world
        rig:AddComponent(CameraRig, { Priority = 5, FieldOfView = 60 })
        rig:AddComponent(Orbit, { Target = target, Distance = 10, Pitch = 0, Height = 0 })
        assert(not pcall(function() rig:AddComponent(Follow) end), "one position behaviour a rig")
        local camera = world.CurrentCamera
        assert(camera.DefaultBlendTime == 0.5 and camera.DefaultBlendStyle == Enum.CameraBlendStyle.EaseInOut)
        camera.DefaultBlendStyle = Enum.CameraBlendStyle.Cut
        assert(not pcall(function() camera.DefaultBlendStyle = Enum.CameraBlendStyle.Default end))
        _G.rig, _G.camera = rig, camera
        "#,
        "rigs",
    );
    world.borrow_mut().step_camera_brain(1.0 / 60.0, None);
    run_checked(
        &host,
        r#"
        assert(_G.camera.LiveRig == _G.rig, "the rig is live")
        local at = _G.camera.Transform.Position
        assert((at - Vector3.new(0, 0, 10)).Magnitude < 0.01, tostring(at))
        assert(math.abs(_G.camera.FieldOfView - 60) < 0.01)
        _G.rig:GetComponent(CameraRig).Enabled = false
        "#,
        "live",
    );
    world.borrow_mut().step_camera_brain(1.0 / 60.0, None);
    run_checked(&host, "assert(_G.camera.LiveRig == nil)", "off");
    assert!(world.borrow().live_camera_rig().is_none());
}

#[test]
fn astra_extensions_modify_camera_pose() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        for i, x in { -5, 5 } do
            local member = Instance.new("Object")
            member.Position = Vector3.new(x, 0, 0)
            member:AddTag("Squad")
            member.Parent = world
        end
        local group = Instance.new("Object")
        group.Parent = world
        group:AddComponent(TargetGroup, { Tag = "Squad", Padding = 0 })
        local states = Instance.new("Object")
        states.Name = "States"
        states.Parent = world
        states:AddComponent(CameraRig, { Priority = 5, FieldOfView = 70 })
        states:AddComponent(StateDrivenRig)
        assert(not pcall(function() states:AddComponent(Orbit) end), "a state-driven rig has no behaviours of its own")
        states:AddComponent(ImpulseListener, { Gain = 2 })
        local wide = Instance.new("Object")
        wide.Name = "Default"
        wide.Position = Vector3.new(0, 0, 40)
        wide.Parent = states
        wide:AddComponent(CameraRig, { FieldOfView = 70 })
        wide:AddComponent(GroupComposer, { Target = group, Framing = 0.5, Damping = 0 })
        local source = Instance.new("Object")
        source.Parent = world
        source:AddComponent(ImpulseSource, { Shape = Enum.ImpulseShape.Bump, Strength = 0.5, Duration = 0.5, Radius = 0 })
        local camera = world.CurrentCamera
        assert(not pcall(function() camera:GenerateImpulse(group) end), "only a source")
        _G.states, _G.wide, _G.source, _G.camera = states, wide, source, camera
        "#,
        "extensions",
    );
    world.borrow_mut().step_camera_brain(1.0 / 60.0, None);
    run_checked(
        &host,
        r#"
        assert(_G.camera.LiveRig == _G.states, "the state-driven rig is live, not its child")
        local at = _G.camera.Transform.Position
        local distance = 5 / (0.5 * math.tan(math.rad(35)))
        assert((at - Vector3.new(0, 0, distance)).Magnitude < 0.01, tostring(at))
        _G.camera:GenerateImpulse(_G.source)
        "#,
        "framed",
    );
    for _ in 0..15 {
        world.borrow_mut().step_camera_brain(1.0 / 60.0, None);
    }
    run_checked(
        &host,
        r#"
        local y = _G.camera.Transform.Position.Y
        assert(math.abs(y + 1) < 0.05, "a bump down, twice over: " .. y)
        "#,
        "shaken",
    );
}

#[test]
fn scene_frame_uses_nested_rig() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local gui = Instance.new("ScreenGui")
        gui.Parent = game:GetService("Shared")
        local frame = Instance.new("SceneFrame")
        frame.Parent = gui
        local camera = Instance.new("Camera")
        camera.Parent = frame
        frame.CurrentCamera = camera
        local item = Object.block()
        item.Position = Vector3.new(0, 0, 0)
        item.Parent = frame
        local rig = Instance.new("Object")
        rig.Parent = frame
        rig:AddComponent(CameraRig, { Priority = 5 })
        rig:AddComponent(Orbit, { Target = item, Distance = 6, Pitch = 0, Height = 0 })
        _G.frameCamera, _G.rig = camera, rig
        _G.worldAt = world.CurrentCamera.Transform.Position
        "#,
        "preview",
    );
    world.borrow_mut().step_camera_brain(1.0 / 60.0, None);
    run_checked(
        &host,
        r#"
        assert(_G.frameCamera.LiveRig == _G.rig, "the frame's camera shows its rig")
        local at = _G.frameCamera.Transform.Position
        assert((at - Vector3.new(0, 0, 6)).Magnitude < 0.01, tostring(at))
        assert(world.CurrentCamera.LiveRig == nil, "the World's does not")
        assert(world.CurrentCamera.Transform.Position == _G.worldAt)
        "#,
        "previewed",
    );
}

#[test]
fn local_players_have_independent_camera_brains() {
    let world = crate::WorldRef::new(crate::world::World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    world.borrow_mut().add_player(1, "One");
    world.borrow_mut().set_local_player_id(Some(1));
    let host =
        crate::scripting::host::setup::ScriptHost::new_client(world.clone(), "Split").unwrap();
    run_checked(
        &host,
        r#"
        local players = game:GetService("Players")
        local two = players:AddLocal({ Device = Enum.UserInputType.Gamepad2, Name = "Two" })
        local one = players:GetPlayerByUserId(1)
        assert(one.Camera == world.CurrentCamera, "the primary looks through the current camera")
        local camera = two.Camera
        assert(camera and camera ~= world.CurrentCamera, "a local player has their own")
        world.CurrentCamera.ChannelMask = 1
        camera.ChannelMask = 2
        local function rig(channel, at)
            local r = Instance.new("Object")
            r.Position = at
            r.Parent = world
            r:AddComponent(CameraRig, { Channels = channel })
            return r
        end
        _G.first, _G.second = rig(1, Vector3.new(1, 0, 0)), rig(2, Vector3.new(2, 0, 0))
        _G.two, _G.camera = two, camera
        "#,
        "split",
    );
    world.borrow_mut().step_camera_brain(1.0 / 60.0, Some(1));
    run_checked(
        &host,
        r#"
        assert(world.CurrentCamera.LiveRig == _G.first)
        assert(_G.camera.LiveRig == _G.second)
        assert(_G.camera.Transform.Position == Vector3.new(2, 0, 0))
        game:GetService("Players"):RemoveLocal(_G.two)
        assert(_G.camera.Parent == nil, "their camera goes with them")
        "#,
        "split shown",
    );
}

#[test]
fn astra_custom_behaviors_modify_camera_pose() {
    let (world, host) = host();
    host.allow_local_scripts();
    for (name, source) in [
        (
            "Lift",
            "return Component.define({ Height = Component.number(5) }, { on = { 'Object' } })",
        ),
        (
            "Bob",
            "return Component.define({ Amount = Component.number(1) }, { on = { 'Object' } })",
        ),
        (
            "Broken",
            "return Component.define({ Amount = Component.number(1) }, { on = { 'Object' } })",
        ),
    ] {
        crate::scripting::tests::define_shared_component(&world, name, source);
    }
    run_checked(
        &host,
        r#"
        local Lift = require(game.Shared.Lift)
        local Bob = require(game.Shared.Bob)
        local Broken = require(game.Shared.Broken)
        assert(not pcall(function() CameraBehaviours.Define(Orbit, { Stage = "Aim", Update = print }) end), "a built-in is not a behaviour")
        assert(not pcall(function() CameraBehaviours.Define(Lift, { Stage = "Body", Update = print }) end), "a stage it knows")
        assert(not pcall(function() CameraBehaviours.Define(Lift, { Stage = "Aim" }) end), "Update is asked for")
        assert(not pcall(function() CameraBehaviours.Define(Lift, { Stage = "Aim", Update = print, Prio = 1 }) end), "an unknown field")
        CameraBehaviours.Define(Lift, {
            Stage = "Position",
            Update = function(rig, shot, dt)
                assert(typeof(rig) == "Instance" and dt > 0)
                shot.Transform = Transform.new(shot.Transform.Position.X, rig:GetComponent(Lift).Height, 10)
            end,
        })
        CameraBehaviours.Define(Bob, {
            Stage = "Extension",
            Update = function(rig, shot)
                shot.Transform += Vector3.new(rig:GetComponent(Bob).Amount, 0, 0)
                shot.FieldOfView += 10
            end,
        })
        CameraBehaviours.Define(Broken, { Stage = "Extension", Update = function() error("no") end })
        local target = Instance.new("Object")
        target.Parent = world
        local rig = Instance.new("Object")
        rig.Position = Vector3.new(0, 0, 10)
        rig.Parent = world
        rig:AddComponent(CameraRig, { Priority = 5, FieldOfView = 60 })
        rig:AddComponent(LookAt, { Target = target })
        rig:AddComponent(Lift)
        rig:AddComponent(Broken)
        _G.rig, _G.camera = rig, world.CurrentCamera
        "#,
        "behaviours",
    );
    host.step_with_world(1.0 / 60.0);
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|line| line.contains("camera behaviour Broken failed")),
        "{errors:?}"
    );
    run_checked(
        &host,
        r#"
        _G.rig:RemoveComponent("Broken")
        local at = _G.camera.Transform.Position
        assert((at - Vector3.new(0, 5, 10)).Magnitude < 1e-3, "lifted: " .. tostring(at))
        assert(_G.camera.Transform.LookVector.Y < -0.3, "the look-at aims from there")
        _G.rig:AddComponent("Bob", { Amount = 2 })
        "#,
        "lifted",
    );
    for _ in 0..3 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local at = _G.camera.Transform.Position
        assert((at - Vector3.new(2, 5, 10)).Magnitude < 1e-3, "bobbed once, not piled up: " .. tostring(at))
        assert(math.abs(_G.camera.FieldOfView - 70) < 1e-3, tostring(_G.camera.FieldOfView))
        "#,
        "bobbed",
    );
}

#[test]
fn client_behaviour_sees_local_player() {
    let (world, host) = host();
    host.allow_local_scripts();
    {
        let mut world = world.borrow_mut();
        world.add_player(7, "Ann");
        world.set_local_player_id(Some(7));
    }
    crate::scripting::tests::define_shared_component(
        &world,
        "Lean",
        "return Component.define({ Amount = Component.number(1) }, { on = { 'Object' } })",
    );
    crate::scripting::tests::client_script(
        &world,
        r#"
        local Lean = require(game.Shared.Lean)
        CameraBehaviours.Define(Lean, {
            Stage = "Position",
            Update = function(rig)
                local player = game:GetService("Players").LocalPlayer
                rig.Name = if player then player.Name else "nobody"
            end,
        })
        "#,
    );
    run_checked(
        &host,
        r#"
        local rig = Instance.new("Object")
        rig.Parent = world
        rig:AddComponent(CameraRig, { Priority = 5 })
        rig:AddComponent(require(game.Shared.Lean))
        _G.rig = rig
        "#,
        "rig",
    );
    for _ in 0..3 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(&host, "assert(_G.rig.Name == 'Ann', _G.rig.Name)", "seen");
}

#[test]
fn extension_sets_absolute_shot_and_chains() {
    let (world, host) = host();
    host.allow_local_scripts();
    for name in ["Bench", "Lean"] {
        crate::scripting::tests::define_shared_component(
            &world,
            name,
            "return Component.define({ Amount = Component.number(1) }, { on = { 'Object' } })",
        );
    }
    run_checked(
        &host,
        r#"
        local rig = Instance.new("Object")
        rig.Position = Vector3.new(0, 0, 10)
        rig.Parent = world
        rig:AddComponent(CameraRig, { Priority = 5, FieldOfView = 60 })
        rig:AddComponent("Bench")
        _G.rig = rig
        _G.goal = Transform.new(4, 5, 6) * Transform.fromEulerAnglesYXZ(-0.3, math.rad(90), 0)
        CameraBehaviours.Define(require(game.Shared.Bench), {
            Stage = "Extension",
            Update = function(_, shot)
                shot.Transform = _G.goal
                shot.FieldOfView = 30
            end,
        })
        CameraBehaviours.Define(require(game.Shared.Lean), {
            Stage = "Extension",
            Update = function(_, shot)
                _G.found = shot.Transform.Position
                shot.Transform += Vector3.new(0, 1, 0)
            end,
        })
        "#,
        "extensions",
    );
    host.step_with_world(1.0 / 60.0);
    for _ in 0..4 {
        host.step_with_world(1.0 / 60.0);
        run_checked(
            &host,
            r#"
            local camera = world.CurrentCamera
            assert((camera.Transform.Position - _G.goal.Position).Magnitude < 1e-3, "at its goal: " .. tostring(camera.Transform.Position))
            assert(camera.Transform.LookVector:Dot(_G.goal.LookVector) > 0.9999, "facing as asked: " .. tostring(camera.Transform.LookVector))
            assert(math.abs(camera.FieldOfView - 30) < 1e-3, tostring(camera.FieldOfView))
            "#,
            "held",
        );
    }
    run_checked(&host, r#"_G.rig:AddComponent("Lean")"#, "lean");
    for _ in 0..3 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        assert((_G.found - _G.goal.Position).Magnitude < 1e-3, "the second starts from the first's: " .. tostring(_G.found))
        local at = world.CurrentCamera.Transform.Position
        assert((at - _G.goal.Position - Vector3.new(0, 1, 0)).Magnitude < 1e-3, "both apply once: " .. tostring(at))
        "#,
        "chained",
    );
}

#[test]
fn position_behaviour_holds_full_transform() {
    let (world, host) = host();
    host.allow_local_scripts();
    crate::scripting::tests::define_shared_component(
        &world,
        "Shooter",
        "return Component.define({ Height = Component.number(5) }, { on = { 'Object' } })",
    );
    run_checked(
        &host,
        r#"
        local Shooter = require(game.Shared.Shooter)
        local rig = Instance.new("Object")
        rig.Parent = world
        rig:AddComponent(CameraRig, { Priority = 5 })
        rig:AddComponent(Shooter)
        _G.goal = Transform.new(3, 4, 5) * Transform.fromEulerAnglesYXZ(-0.3, math.rad(90), 0)
        CameraBehaviours.Define(Shooter, {
            Stage = "Position",
            Update = function(_, shot) shot.Transform = _G.goal end,
        })
        "#,
        "rig",
    );
    for frame in 0..6 {
        host.step_with_world(1.0 / 60.0);
        if frame == 0 {
            continue;
        }
        run_checked(
            &host,
            r#"
            local at = world.CurrentCamera.Transform
            assert((at.Position - _G.goal.Position).Magnitude < 1e-3, "stands there: " .. tostring(at.Position))
            assert(at.LookVector:Dot(_G.goal.LookVector) > 0.9999, "faces its way: " .. tostring(at.LookVector))
            "#,
            "held",
        );
    }
}
