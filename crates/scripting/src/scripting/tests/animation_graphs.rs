use super::SeenObjects;
use glam::{EulerRot, Vec3};

use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::tests::{assert_no_script_errors, host, run_checked};

const HELPERS: &str = r#"
    function clip(name, angle, looped)
        local sequence = Instance.new("KeyframeSequence")
        sequence.Name = name
        sequence.Loop = looped or false
        for index, at in ipairs({0, 1}) do
            local keyframe = Instance.new("Keyframe")
            keyframe.Time = at
            local torso = Instance.new("Pose")
            torso.Name = "RootPart"
            local inner = Instance.new("Pose")
            inner.Name = "Torso"
            local arm = Instance.new("Pose")
            arm.Name = "Right Arm"
            arm.Transform = Transform.Angles(index == 1 and 0 or angle, 0, 0)
            inner:AddSubPose(arm)
            torso:AddSubPose(inner)
            keyframe:AddPose(torso)
            sequence:AddKeyframe(keyframe)
        end
        return sequence
    end
    function graphOf(json, clips)
        local graph = Instance.new("AnimationGraph")
        graph.Name = "Locomotion"
        graph.GraphData = json
        for _, sequence in clips do
            sequence.Parent = graph
        end
        graph.Parent = world
        return graph
    end
    LOCOMOTION = [[{
        "parameters": [
            {"name": "Speed", "kind": "float"},
            {"name": "Wave", "kind": "trigger"},
            {"name": "Crouched", "kind": "bool"}
        ],
        "layers": [{
            "name": "Base",
            "machine": {
                "entry": "Idle",
                "states": [
                    {"name": "Idle", "motion": {"kind": "clip", "clip": "Idle"}},
                    {"name": "Walk", "motion": {"kind": "clip", "clip": "Walk"}},
                    {"name": "Wave", "motion": {"kind": "clip", "clip": "Wave"}}
                ],
                "transitions": [
                    {"from": "Idle", "to": "Walk", "duration": 0,
                     "conditions": [{"param": "Speed", "op": "greater", "value": 1}]},
                    {"from": "Walk", "to": "Idle", "duration": 0,
                     "conditions": [{"param": "Speed", "op": "less", "value": 1}]},
                    {"to": "Wave", "duration": 0,
                     "conditions": [{"param": "Wave", "op": "isTrue"}]}
                ]
            }
        }]
    }]]
"#;

fn run_for(host: &ScriptHost, seconds: f32) {
    let steps = (seconds * 60.0).round() as usize;
    for _ in 0..steps {
        host.step(1.0 / 60.0);
    }
}

fn shoulder(world: &WorldRef, player: i64) -> f32 {
    let world = world.borrow();
    let model = world.player_body(player).expect("a character");
    let id = world
        .instances()
        .find_first_child(model, "Right Shoulder", true)
        .expect("a right shoulder");
    let InstanceComponent::Joint(joint) = &world.node(id).unwrap().component else {
        panic!("a Motor6D");
    };
    joint.transform_rotation.to_euler(EulerRot::XYZ).0
}

#[test]
fn graph_players_follow_parameters_and_report_state_changes() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            r#"
            {HELPERS}
            character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
            graph = graphOf(LOCOMOTION, {{ clip("Idle", 0.3), clip("Walk", 1.0), clip("Wave", -1.0) }})
            changes = {{}}
            locomotion = character:LoadGraph(graph)
            locomotion.StateChanged:Connect(function(layer, state, previous)
                table.insert(changes, layer .. ":" .. tostring(previous) .. ">" .. state)
            end)
            assert(locomotion.IsPlaying, "a loaded graph plays at once")
            assert(locomotion.State == "Idle", "it starts at its entry state")
            assert(locomotion.Graph == graph)
            assert(locomotion:Get("Speed") == 0 and locomotion:Get("Crouched") == false)
            locomotion:Set("Speed", 5)
            "#
        ),
        "graph-load",
    );
    run_for(&host, 1.5);
    assert_no_script_errors(&host, "graph-step");
    assert!(
        (shoulder(&world, 7) - 1.0).abs() < 0.02,
        "walking: {}",
        shoulder(&world, 7)
    );
    run_checked(
        &host,
        r#"
        assert(locomotion.State == "Walk", "Speed 5 walks, got " .. tostring(locomotion.State))
        assert(table.concat(changes, ",") == "Base:Idle>Walk", table.concat(changes, ","))
        assert(#character:GetPlayingGraphs() == 1)
        local playing = character:GetPlayingGraphs()[1]
        assert(playing:Get("Speed") == 5)
        assert(playing:GetParameters().Speed == 5)
        locomotion:Fire("Wave")
        "#,
        "graph-walking",
    );
    run_for(&host, 1.5);
    assert_no_script_errors(&host, "graph-wave");
    assert!(
        (shoulder(&world, 7) + 1.0).abs() < 0.02,
        "waving: {}",
        shoulder(&world, 7)
    );
    run_checked(
        &host,
        r#"
        assert(locomotion.State == "Wave")
        assert(locomotion:Get("Wave") == false, "the trigger was used up")
        locomotion:CrossFade("Idle", 0)
        assert(locomotion.State == "Idle")
        locomotion:Set("Speed", 0)
        "#,
        "graph-crossfade",
    );
    run_for(&host, 1.5);
    assert!(
        (shoulder(&world, 7) - 0.3).abs() < 0.02,
        "idle: {}",
        shoulder(&world, 7)
    );
    run_checked(
        &host,
        r#"
        locomotion:Stop(0)
        "#,
        "graph-stop",
    );
    host.step(0.1);
    assert!(
        shoulder(&world, 7).abs() < 1.0e-4,
        "stopped graphs let go: {}",
        shoulder(&world, 7)
    );
}

#[test]
fn graph_players_reject_bad_parameters_and_states() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            r#"
            {HELPERS}
            local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
            local graph = graphOf(LOCOMOTION, {{ clip("Idle", 0.3), clip("Walk", 1.0), clip("Wave", -1.0) }})
            local locomotion = character:LoadGraph(graph)
            local function fails(f, needle)
                local ok, message = pcall(f)
                assert(not ok, "expected an error mentioning " .. needle)
                assert(string.find(tostring(message), needle, 1, true), tostring(message))
            end
            fails(function() locomotion:Set("Nope", 1) end, "no parameter called Nope")
            fails(function() locomotion:Set("Speed", true) end, "pass a number")
            fails(function() locomotion:Set("Crouched", "yes") end, "takes a boolean")
            fails(function() locomotion:Fire("Speed") end, "Fire sets triggers")
            fails(function() locomotion:CrossFade("Swim") end, "no state called Swim")
            fails(function() locomotion:GetLayer("Upper") end, "no layer called Upper")
            fails(function() character:LoadGraph(world) end, "AnimationGraph")
            locomotion:Set("Crouched", true)
            assert(locomotion:Get("Crouched") == true)
            local layer = locomotion:GetLayer("Base")
            assert(layer.Name == "Base" and layer.Index == 1 and layer.Weight == 1)
            layer:AdjustWeight(0.5, 0)
            assert(layer.Weight == 0.5)
            assert(#locomotion:GetLayers() == 1)
            locomotion.Priority = Enum.AnimationPriority.Action
            assert(locomotion.Priority == Enum.AnimationPriority.Action)
            locomotion.Speed = 2
            assert(locomotion.Speed == 2)
            "#
        ),
        "graph-errors",
    );
}

#[test]
fn graph_markers_reach_scripts() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            r#"
            {HELPERS}
            local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
            local walk = clip("Walk", 1.0, true)
            local keyframe = walk:GetKeyframes()[2]
            local marker = Instance.new("KeyframeMarker")
            marker.Name = "Footstep"
            marker.Value = "Left"
            marker.Parent = keyframe
            assert(marker.Value == "Left")
            local graph = graphOf([[{{"layers": [{{"name": "Base", "machine": {{"states": [
                {{"name": "Walk", "motion": {{"kind": "clip", "clip": "Walk"}}}}
            ]}}}}]}}]], {{ walk }})
            steps = {{}}
            local locomotion = character:LoadGraph(graph)
            locomotion:GetMarkerReachedSignal("Footstep"):Connect(function(value, layer)
                table.insert(steps, value .. "@" .. layer)
            end)
            anyMarkers = 0
            locomotion.MarkerReached:Connect(function(name, value, layer)
                anyMarkers += 1
            end)
            local animation = Instance.new("Animation")
            local copy = walk:Clone()
            -- The same marker reaches a plain AnimationTrack too.
            copy.Parent = animation
            local track = character:LoadAnimation(animation)
            trackSteps = 0
            track:GetMarkerReachedSignal("Footstep"):Connect(function(value)
                assert(value == "Left")
                trackSteps += 1
            end)
            track:Play(0, 0.01)
            "#
        ),
        "graph-markers",
    );
    for _ in 0..150 {
        host.step(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "graph-markers-step");
    run_checked(
        &host,
        r#"
        assert(#steps == 2, "two plays, two footsteps: " .. #steps)
        assert(steps[1] == "Left@Base", steps[1])
        assert(anyMarkers == 2)
        assert(trackSteps == 2, "the track heard " .. trackSteps)
        "#,
        "graph-markers-check",
    );
}

fn build_arm(world: &WorldRef) -> (InstanceId, InstanceId, InstanceId) {
    let mut world = world.borrow_mut();
    let world_root = world.world_root_id();
    let model = world.create_instance(ClassId::Object).unwrap();
    world.node_mut(model).unwrap().name = "Arm".to_owned();
    assert!(world.set_instance_parent(model, Some(world_root)));
    let mut part = |name: &str, at: Vec3| {
        let id = world.spawn(
            asterune_runtime::world_api::Object::block()
                .named(name)
                .anchored()
                .size(Vec3::new(0.5, 2.0, 0.5))
                .at(at),
        );
        assert!(world.set_instance_parent(id, Some(model)));
        id
    };
    let base = part("Base", Vec3::new(0.0, 5.0, 0.0));
    let upper = part("Upper", Vec3::new(0.0, 4.0, 0.0));
    let lower = part("Lower", Vec3::new(0.0, 2.0, 0.0));
    world
        .add_builtin(
            model,
            crate::instance::object::BuiltinComponent::Animator(
                crate::instance::object::Animator {
                    stamp: 0,
                    skeleton_root: Some(base),
                },
            ),
        )
        .unwrap();
    let mut motor = |name: &str, object0: InstanceId, object1: InstanceId, c0: Vec3, c1: Vec3| {
        let id = world.create_instance(ClassId::Motor6D).unwrap();
        world.node_mut(id).unwrap().name = name.to_owned();
        if let InstanceComponent::Joint(joint) = &mut world.node_mut(id).unwrap().component {
            joint.object0 = Some(object0);
            joint.object1 = Some(object1);
            joint.c0_position = c0;
            joint.c1_position = c1;
        }
        assert!(world.set_instance_parent(id, Some(object0)));
    };
    motor(
        "Shoulder",
        base,
        upper,
        Vec3::ZERO,
        Vec3::new(0.0, 1.0, 0.0),
    );
    motor(
        "Elbow",
        upper,
        lower,
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    (model, upper, lower)
}

#[test]
fn ik_controls_reach_for_target() {
    let (world, host) = host();
    let (model, _, lower) = build_arm(&world);
    run_checked(
        &host,
        r#"
        local arm = world.Arm
        local goal = Object.block()
        goal.Name = "Goal"
        goal:RemoveComponent(RigidBody)
        goal.Position = Vector3.new(1.5, 3, 0)
        goal.Parent = world
        ik = Instance.new("IKControl")
        ik.ChainRoot = arm.Upper
        ik.EndEffector = arm.Lower
        ik.EndEffectorOffset = Vector3.new(0, -1, 0)
        ik.Target = goal
        ik.Parent = arm
        assert(ik.ChainRoot == arm.Upper and ik.Target == goal)
        assert(ik.Enabled and ik.Weight == 1 and ik.Priority == 0)
        assert(ik.Solver == Enum.IKSolver.Auto)
        ik.Solver = Enum.IKSolver.TwoBone
        assert(ik.Solver == Enum.IKSolver.TwoBone)
        assert(ik:IsA("RigControl") and ik:IsA("IKControl"))
        "#,
        "ik-setup",
    );
    host.step(1.0 / 60.0);
    assert_no_script_errors(&host, "ik-step");
    let hand = {
        let world = world.borrow();
        let part = world.seen_id(lower).expect("the lower arm");
        part.position + part.rotation * Vec3::new(0.0, -1.0, 0.0)
    };
    assert!(
        hand.distance(Vec3::new(1.5, 3.0, 0.0)) < 0.05,
        "the hand reached {hand}"
    );
    let _ = model;
    run_checked(&host, "ik.Weight = 0.5", "ik-half");
    host.step(1.0 / 60.0);
    let hand = {
        let world = world.borrow();
        let part = world.seen_id(lower).expect("the lower arm");
        part.position + part.rotation * Vec3::new(0.0, -1.0, 0.0)
    };
    assert!(
        hand.distance(Vec3::new(1.5, 3.0, 0.0)) > 0.1,
        "half weight falls short: {hand}"
    );
    run_checked(&host, "ik.Enabled = false", "ik-off");
    host.step(1.0 / 60.0);
    let rest = world.borrow().world_pose(lower).unwrap().position;
    assert!(rest.distance(Vec3::new(0.0, 2.0, 0.0)) < 1.0e-3, "{rest}");
}

#[test]
fn look_at_control_auto_detects_head() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
        local body = game:GetService("Players"):GetPlayers()[1].Controlled
        look = Instance.new("LookAtControl")
        look.TargetPosition = body.Head.Position + Vector3.new(-10, 0, -10)
        look.Parent = body
        "#,
        "look-setup",
    );
    host.step(1.0 / 60.0);
    assert_no_script_errors(&host, "look-step");
    let turned = {
        let world = world.borrow();
        let model = world.player_body(7).unwrap();
        let id = world
            .instances()
            .find_first_child(model, "Neck", true)
            .unwrap();
        let InstanceComponent::Joint(joint) = &world.node(id).unwrap().component else {
            panic!()
        };
        joint.c0_rotation * joint.transform_rotation * joint.c1_rotation.inverse()
    };
    let facing = turned * Vec3::NEG_Z;
    let yaw = (-facing.x).atan2(-facing.z).to_degrees();
    assert!((yaw - 45.0).abs() < 2.0, "the head turned {yaw}°");
}

#[test]
fn rig_controls_validate_property_values() {
    let (world, host) = host();
    build_arm(&world);
    run_checked(
        &host,
        r#"
        local arm = world.Arm
        local function fails(f, needle)
            local ok, message = pcall(f)
            assert(not ok, "expected an error mentioning " .. needle)
            assert(string.find(tostring(message), needle, 1, true), tostring(message))
        end
        local ik = Instance.new("IKControl")
        fails(function() ik.EndEffector = world end, "Object")
        fails(function() ik.Target = game end, "Object")
        fails(function() ik.Weight = "heavy" end, "number")
        fails(function() ik.MaxYaw = 10 end, "not a valid member")
        ik.Weight = 4
        assert(ik.Weight == 1, "weights clamp")
        ik.ChainLength = 0
        assert(ik.ChainLength == 1)
        local look = Instance.new("LookAtControl")
        fails(function() look.Axis = Vector3.zero end, "cannot be zero")
        look.Axis = Vector3.new(0, 0, -2)
        assert(look.Axis == Vector3.new(0, 0, -1))
        look.MaxYaw = 500
        assert(look.MaxYaw == 180)
        local spring = Instance.new("SpringControl")
        assert(spring.Stiffness == 120 and spring.Damping == 8)
        spring.Gravity = Vector3.new(0, -1.4, 0)
        assert(math.abs(spring.Gravity.Y + 1.4) < 1e-6)
        local feet = Instance.new("FootPlacementControl")
        assert(feet.AlignToGround and feet.AdjustPelvis and math.abs(feet.StepHeight - 0.42) < 1e-6)
        local marker = Instance.new("KeyframeMarker")
        marker.Value = "Heavy"
        assert(marker.Value == "Heavy")
        local graph = Instance.new("AnimationGraph")
        fails(function() graph.GraphData = "{not json" end, "not a graph")
        "#,
        "control-properties",
    );
}
