use super::SeenObjects;
use glam::{EulerRot, Vec3};

use crate::WorldRef;
use crate::animation::rig_runtime;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::scripting::tests::{host, run_checked};
use crate::serialize;

const SEQUENCE_HELPER: &str = r#"
    local provider = game:GetService("Animations")
    function makeAnimation(name, parent, part, angle, priority, looped)
        local sequence = Instance.new("KeyframeSequence")
        sequence.Name = name
        sequence.Loop = looped or false
        sequence.Priority = priority
        for index, at in ipairs({0, 1}) do
            local keyframe = Instance.new("Keyframe")
            keyframe.Name = index == 1 and "Start" or "End"
            keyframe.Time = at
            local outer = Instance.new("Pose")
            outer.Name = parent
            local pose = Instance.new("Pose")
            pose.Name = part
            pose.Transform = Transform.Angles(index == 1 and 0 or angle, 0, 0)
            outer:AddSubPose(pose)
            keyframe:AddPose(outer)
            sequence:AddKeyframe(keyframe)
        end
        local animation = Instance.new("Animation")
        animation.AnimationId = provider:Register(sequence)
        return animation
    end
"#;

fn joint_angle(world: &WorldRef, model: InstanceId, joint: &str) -> f32 {
    let world = world.borrow();
    let joint_id = world
        .instances()
        .find_first_child(model, joint, true)
        .unwrap_or_else(|| panic!("{joint} exists"));
    let InstanceComponent::Joint(joint) = &world.node(joint_id).unwrap().component else {
        panic!("{joint} is a Motor6D");
    };
    joint.transform_rotation.to_euler(EulerRot::XYZ).0
}

#[test]
fn action_track_overrides_core_track() {
    for core_first in [true, false] {
        let (world, host) = host();
        world
            .borrow_mut()
            .add_player_with_body(7, "alice", Vec3::ZERO);
        let order = if core_first {
            "core, action"
        } else {
            "action, core"
        };
        run_checked(
            &host,
            &format!(
                r#"
                {SEQUENCE_HELPER}
                local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
                local core = character:LoadAnimation(makeAnimation("walk", "Torso", "Right Arm", 1.0, Enum.AnimationPriority.Core))
                local action = character:LoadAnimation(makeAnimation("slash", "Torso", "Right Arm", -1.0, Enum.AnimationPriority.Action))
                for _, track in ipairs({{ {order} }}) do
                    track:Play(0, 1, 1)
                end
                "#
            ),
            "action-over-core",
        );
        host.step(1.0);
        let model = world.borrow().player_body(7).unwrap();
        let angle = joint_angle(&world, model, "Right Shoulder");
        assert!(
            (angle + 1.0).abs() < 0.05,
            "with the tracks played as {order} the Action should own the shoulder at -1 rad, got {angle}"
        );
    }
}

#[test]
fn equal_priority_blend_is_order_independent() {
    let mut poses = Vec::new();
    for reversed in [false, true] {
        let (world, host) = host();
        world
            .borrow_mut()
            .add_player_with_body(7, "alice", Vec3::ZERO);
        let order = if reversed { "b, a" } else { "a, b" };
        run_checked(
            &host,
            &format!(
                r#"
                {SEQUENCE_HELPER}
                local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
                local a = character:LoadAnimation(makeAnimation("a", "Torso", "Right Arm", 1.2, Enum.AnimationPriority.Movement))
                local b = character:LoadAnimation(makeAnimation("b", "Torso", "Right Arm", 0.4, Enum.AnimationPriority.Movement))
                for _, track in ipairs({{ {order} }}) do
                    track:Play(0, 0.5, 1)
                end
                "#
            ),
            "commutative-blend",
        );
        host.step(1.0);
        let model = world.borrow().player_body(7).unwrap();
        poses.push(joint_angle(&world, model, "Right Shoulder"));
    }
    assert!(
        (poses[0] - poses[1]).abs() < 1.0e-4,
        "the same two half-weight tracks gave {:?} depending on play order",
        poses
    );
    assert!((poses[0] - 0.8).abs() < 0.02, "{}", poses[0]);

    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            r#"
            {SEQUENCE_HELPER}
            local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
            character:LoadAnimation(makeAnimation("a", "Torso", "Right Arm", 1.0, Enum.AnimationPriority.Movement)):Play(0, 0.5, 1)
            "#
        ),
        "half-weight",
    );
    host.step(1.0);
    let model = world.borrow().player_body(7).unwrap();
    let angle = joint_angle(&world, model, "Right Shoulder");
    assert!((angle - 0.5).abs() < 0.02, "{angle}");
}

#[test]
fn stopping_track_preserves_other_pose() {
    for destroy in [false, true] {
        let (world, host) = host();
        world
            .borrow_mut()
            .add_player_with_body(7, "alice", Vec3::ZERO);
        let leave = if destroy {
            "arm:Destroy()"
        } else {
            "arm:Stop(0)"
        };
        run_checked(
            &host,
            &format!(
                r#"
                {SEQUENCE_HELPER}
                local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
                local legs = character:LoadAnimation(makeAnimation("legs", "Torso", "Right Leg", 0.9, Enum.AnimationPriority.Core, true))
                local arm = character:LoadAnimation(makeAnimation("arm", "Torso", "Right Arm", 0.9, Enum.AnimationPriority.Action, true))
                legs:Play(0, 1, 1)
                arm:Play(0, 1, 1)
                function leaveArm() {leave} end
                "#
            ),
            "leave-one-track",
        );
        host.step(0.5);
        let model = world.borrow().player_body(7).unwrap();
        let hip_before = joint_angle(&world, model, "Right Hip");
        assert!((hip_before - 0.45).abs() < 0.05, "{hip_before}");
        assert!((joint_angle(&world, model, "Right Shoulder") - 0.45).abs() < 0.05);
        run_checked(&host, "leaveArm()", "leave-arm");
        let hip_after = joint_angle(&world, model, "Right Hip");
        assert!(
            (hip_after - hip_before).abs() < 1.0e-5,
            "{} of the arm track reset the hip: {hip_before} -> {hip_after}",
            if destroy { "Destroy" } else { "Stop(0)" }
        );
        assert!(joint_angle(&world, model, "Right Shoulder").abs() < 1.0e-5);
        host.step(0.25);
        assert!((joint_angle(&world, model, "Right Hip") - 0.675).abs() < 0.05);
    }
}

#[test]
fn large_step_reports_all_loops_and_markers() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            r#"
            {SEQUENCE_HELPER}
            local character = game:GetService("Players"):GetPlayers()[1].Controlled:GetComponent(Animator)
            local track = character:LoadAnimation(makeAnimation("spin", "Torso", "Right Arm", 1.0, Enum.AnimationPriority.Core, true))
            loops, ends, starts = 0, 0, 0
            track.DidLoop:Connect(function() loops += 1 end)
            track.KeyframeReached:Connect(function(name)
                if name == "End" then ends += 1 elseif name == "Start" then starts += 1 end
            end)
            track:Play(0, 1, 1)
            spin = track
            "#
        ),
        "multi-loop",
    );
    host.step(2.5);
    run_checked(
        &host,
        r#"
        assert(loops == 2, "DidLoop fired " .. loops .. " times for two and a half loops")
        assert(ends == 2, "the End marker fired " .. ends .. " times")
        assert(starts == 2, "the Start marker fired " .. starts .. " times")
        assert(math.abs(spin.TimePosition - 0.5) < 1e-4, "landed at " .. spin.TimePosition)
        "#,
        "multi-loop-forward",
    );
    run_checked(
        &host,
        "spin:AdjustSpeed(-1) loops, ends, starts = 0, 0, 0",
        "reverse",
    );
    host.step(3.5);
    run_checked(
        &host,
        r#"
        assert(loops == 3, "DidLoop fired " .. loops .. " times running 3.5 loops backwards from 0.5")
        assert(starts == 4, "Start fired " .. starts .. " times")
        assert(ends == 3, "End fired " .. ends .. " times")
        assert(math.abs(spin.TimePosition) < 1e-4, "landed at " .. spin.TimePosition)
        "#,
        "multi-loop-backward",
    );
}

fn build_two_armed_rig(world: &WorldRef) -> InstanceId {
    let mut world = world.borrow_mut();
    let world_root = world.world_root_id();
    let model = world.create_instance(ClassId::Object).unwrap();
    assert!(world.set_instance_parent(model, Some(world_root)));
    let mut part = |name: &str, at: Vec3| {
        let id = world.spawn(
            asterune_runtime::world_api::Object::block()
                .named(name)
                .anchored()
                .size(Vec3::ONE)
                .at(at),
        );
        assert!(world.set_instance_parent(id, Some(model)));
        id
    };
    let body = part("Body", Vec3::new(0.0, 5.0, 0.0));
    let left_shoulder = part("LeftShoulder", Vec3::new(-2.0, 5.0, 0.0));
    let right_shoulder = part("RightShoulder", Vec3::new(2.0, 5.0, 0.0));
    let left_arm = part("Arm", Vec3::new(-2.0, 3.0, 0.0));
    let right_arm = part("Arm", Vec3::new(2.0, 3.0, 0.0));
    world
        .add_builtin(
            model,
            crate::instance::object::BuiltinComponent::Animator(
                crate::instance::object::Animator {
                    stamp: 0,
                    skeleton_root: Some(body),
                },
            ),
        )
        .unwrap();
    let mut motor = |name: &str, object0: InstanceId, object1: InstanceId, c0: Vec3| {
        let id = world.create_instance(ClassId::Motor6D).unwrap();
        world.node_mut(id).unwrap().name = name.to_owned();
        if let InstanceComponent::Joint(joint) = &mut world.node_mut(id).unwrap().component {
            joint.object0 = Some(object0);
            joint.object1 = Some(object1);
            joint.c0_position = c0;
        }
        assert!(world.set_instance_parent(id, Some(object0)));
    };
    motor(
        "LeftClavicle",
        body,
        left_shoulder,
        Vec3::new(-2.0, 0.0, 0.0),
    );
    motor(
        "RightClavicle",
        body,
        right_shoulder,
        Vec3::new(2.0, 0.0, 0.0),
    );
    motor(
        "LeftElbow",
        left_shoulder,
        left_arm,
        Vec3::new(0.0, -2.0, 0.0),
    );
    motor(
        "RightElbow",
        right_shoulder,
        right_arm,
        Vec3::new(0.0, -2.0, 0.0),
    );
    if world
        .object(model)
        .is_some_and(|object| object.animator().is_none())
    {
        world
            .add_builtin(
                model,
                crate::instance::object::BuiltinComponent::Animator(Default::default()),
            )
            .unwrap();
    }
    model
}

#[test]
fn animation_controller_without_character() {
    let (world, host) = host();
    let model = build_two_armed_rig(&world);
    let model_name = world.borrow().node(model).unwrap().name.clone();
    run_checked(
        &host,
        &format!(
            r#"
            {SEQUENCE_HELPER}
            local model = world:FindFirstChild("{model_name}")
            local controller = model:GetComponent(Animator)
            local wave = controller:LoadAnimation(makeAnimation("wave", "LeftShoulder", "Arm", 1.0, Enum.AnimationPriority.Action, true))
            wave:Play(0, 1, 1)
            assert(#controller:GetPlayingAnimationTracks() == 1)
            "#
        ),
        "controller-rig",
    );
    host.step(0.5);
    let left = joint_angle(&world, model, "LeftElbow");
    let right = joint_angle(&world, model, "RightElbow");
    assert!(
        (left - 0.5).abs() < 0.05,
        "the left Arm should be posed, got {left}"
    );
    assert!(
        right.abs() < 1.0e-5,
        "the right Arm shares a name and must stay at rest, got {right}"
    );
    let world_ref = world.borrow();
    let arm_turns: Vec<f32> = world_ref
        .instances()
        .descendants(model)
        .into_iter()
        .filter_map(|id| world_ref.seen_id(id))
        .filter(|part| part.name == "Arm")
        .map(|part| part.rotation.to_euler(EulerRot::XYZ).0)
        .collect();
    assert_eq!(arm_turns.len(), 2);
    let turned = arm_turns
        .iter()
        .filter(|turn| (**turn - 0.5).abs() < 0.05)
        .count();
    let still = arm_turns.iter().filter(|turn| turn.abs() < 1.0e-4).count();
    assert!(
        turned == 1 && still == 1,
        "exactly one arm turned: {arm_turns:?}"
    );
}

#[test]
fn animation_controllers_have_separate_tracks() {
    let (world, host) = host();
    let first = build_two_armed_rig(&world);
    let second = build_two_armed_rig(&world);
    for (model, tag) in [(first, "first"), (second, "second")] {
        world.borrow_mut().node_mut(model).unwrap().name = tag.to_owned();
    }
    run_checked(
        &host,
        &format!(
            r#"
            {SEQUENCE_HELPER}
            local a = world.first:GetComponent(Animator)
            local b = world.second:GetComponent(Animator)
            local waveA = a:LoadAnimation(makeAnimation("waveA", "LeftShoulder", "Arm", 1.0, Enum.AnimationPriority.Action, true))
            local waveB = b:LoadAnimation(makeAnimation("waveB", "RightShoulder", "Arm", -1.0, Enum.AnimationPriority.Action, true))
            waveA:Play(0, 1, 1)
            waveB:Play(0, 1, 1)
            assert(#a:GetPlayingAnimationTracks() == 1)
            assert(#b:GetPlayingAnimationTracks() == 1)
            assert(a:GetPlayingAnimationTracks()[1] ~= b:GetPlayingAnimationTracks()[1])
            stopB = function() waveB:Stop(0) end
            "#
        ),
        "two-controllers",
    );
    host.step(0.5);
    assert!((joint_angle(&world, first, "LeftElbow") - 0.5).abs() < 0.05);
    assert!(joint_angle(&world, first, "RightElbow").abs() < 1.0e-5);
    assert!(joint_angle(&world, second, "LeftElbow").abs() < 1.0e-5);
    assert!((joint_angle(&world, second, "RightElbow") + 0.5).abs() < 0.05);
    run_checked(&host, "stopB()", "stop-b");
    assert!(
        (joint_angle(&world, first, "LeftElbow") - 0.5).abs() < 0.05,
        "stopping B left A alone"
    );
    assert!(joint_angle(&world, second, "RightElbow").abs() < 1.0e-5);
}

#[test]
fn clip_sequence_takes_priority_over_key() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        &format!(
            "{SEQUENCE_HELPER}\n{}",
            r#"
            local storage = game:GetService("Shared")
            local keyed = makeAnimation("keyed", "Torso", "Right Arm", 1.0, Enum.AnimationPriority.Action)
            local pointed = makeAnimation("pointed", "Torso", "Right Arm", -1.0, Enum.AnimationPriority.Action)
            local sequence = game:GetService("Animations"):Clip(pointed.AnimationId)
            assert(sequence and sequence:IsA("KeyframeSequence"), "the helper registered a sequence")
            local held = sequence:Clone()
            held.Name = "Wave"
            held.Parent = storage

            local animation = Instance.new("Animation")
            animation.Name = "Waving"
            assert(animation.Clip == nil)
            animation.AnimationId = keyed.AnimationId
            animation.Clip = held
            assert(animation.Clip == held)
            assert(not pcall(function() animation.Clip = storage end), "a Clip is a KeyframeSequence")
            animation.Parent = storage

            local character = world:FindFirstChild("alice"):GetComponent(Animator)
            local track = character:LoadAnimation(animation)
            assert(track.Length > 0, "the referenced sequence plays")
            assert(track.Name == "Wave" or track.Animation == animation)
            animation.Clip = nil
            assert(animation.Clip == nil)
            animation.Clip = held
            "#
        ),
        "animation_clip",
    );
    let world = world.borrow();
    let arena = world.instances();
    let animation = arena
        .iter()
        .find(|node| node.name == "Waving")
        .map(|node| node.id)
        .expect("the animation");
    let held = arena
        .iter()
        .find(|node| node.name == "Wave")
        .map(|node| node.id)
        .expect("the sequence");
    assert_eq!(
        rig_runtime::animation_sequence(arena, animation),
        Some(held),
        "Clip wins over AnimationId"
    );
    let bytes = serialize::save_astx(arena).unwrap();
    let loaded = serialize::load_astx(&bytes).unwrap();
    let animation = loaded
        .iter()
        .find(|node| node.name == "Waving")
        .expect("the animation came back");
    let InstanceComponent::Animation(component) = &animation.component else {
        panic!("an Animation");
    };
    let target = component
        .clip
        .and_then(|id| loaded.get(id))
        .expect("Clip came back");
    assert_eq!(target.name, "Wave");
}
