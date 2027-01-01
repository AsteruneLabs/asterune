use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::object::Pose;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_game_core::native::Role;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;
use asterune_game_core::world_api::{Quat, Vec3};
use asterune_game_core::{VrFrameInput, VrHandInput};

use super::DEFAULTS;
use crate::test_support::{no_errors, no_game};

fn client() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Wearer", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, no_game)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "VRHands").unwrap();
    host.set_local_player_id(1);
    (world, host)
}

fn frame() -> VrFrameInput {
    let hand = |x: f32| VrHandInput {
        connected: true,
        grip: Some((Vec3::new(x, 1.1, -0.4), Quat::from_rotation_x(0.3))),
        fingers: Some([0.0, 1.0, 1.0, 1.0, 1.0]),
        ..VrHandInput::default()
    };
    VrFrameInput {
        head: Some((Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY)),
        hands: [hand(-0.2), hand(0.2)],
        origin: (Vec3::new(4.0, 0.0, 2.0), Quat::from_rotation_y(0.5)),
        world_scale: 1.0,
        ..VrFrameInput::default()
    }
}

fn steps(host: &ScriptHost, count: usize) {
    for _ in 0..count {
        host.step(1.0 / 60.0);
    }
}

fn hand(world: &World, name: &str) -> Option<InstanceId> {
    world
        .instances()
        .find_first_child(world.world_root_id(), name, false)
}

#[test]
fn headset_positions_hands_at_controllers() {
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/vr/Client/VRHands"])
        } else {
            client()
        };
        steps(&host, 2);
        assert!(
            hand(&world.borrow(), "LeftHand").is_none(),
            "no headset, no hands (astra {astra})"
        );
        host.set_vr_device(Some("Test Headset"));
        host.set_vr_frame(frame());
        steps(&host, 2);
        {
            let world = world.borrow();
            let left =
                hand(&world, "LeftHand").unwrap_or_else(|| panic!("the left hand (astra {astra})"));
            let right = hand(&world, "RightHand").expect("the right hand");
            let origin = Pose::new(Vec3::new(4.0, 0.0, 2.0), Quat::from_rotation_y(0.5));
            for (id, input) in [(left, 0), (right, 1)] {
                let (position, rotation) = frame().hands[input].grip.unwrap();
                let want = origin.mul(Pose::new(position, rotation));
                let at = world.world_pose(id).unwrap();
                assert!(
                    at.position.distance(want.position) < 1.0e-4,
                    "astra {astra}: {at:?}"
                );
            }
            let materials = world.data_model.get_service(ClassId::Materials).unwrap();
            let variant = world
                .instances()
                .find_first_child(materials, "VRHand", false)
                .expect("the variant");
            assert!(matches!(
                world.node(variant).unwrap().component,
                InstanceComponent::MaterialVariant(_)
            ));
            let mesh = world
                .instances()
                .find_first_child(left, "Mesh", false)
                .unwrap();
            let look = world
                .object(mesh)
                .unwrap()
                .renderable
                .as_ref()
                .unwrap()
                .clone();
            assert_eq!(look.material_variant.as_deref(), Some("VRHand"));
        }
        let before = {
            let world = world.borrow();
            let mesh = world
                .instances()
                .find_first_child(hand(&world, "LeftHand").unwrap(), "Mesh", false)
                .unwrap();
            world
                .object(mesh)
                .unwrap()
                .renderable
                .as_ref()
                .unwrap()
                .color
        };
        world.borrow_mut().vr_mut().comfort.hand_color = [0.2, 0.6, 1.0];
        steps(&host, 2);
        {
            let world = world.borrow();
            let mesh = world
                .instances()
                .find_first_child(hand(&world, "LeftHand").unwrap(), "Mesh", false)
                .unwrap();
            let after = world
                .object(mesh)
                .unwrap()
                .renderable
                .as_ref()
                .unwrap()
                .color;
            assert_ne!(before, after, "astra {astra}");
            assert!(after[2] > after[0], "bluer: {after:?}");
        }
        world.borrow_mut().vr_mut().comfort.controller_models = false;
        steps(&host, 2);
        assert!(
            hand(&world.borrow(), "LeftHand").is_none(),
            "hidden hands go (astra {astra})"
        );
        assert!(hand(&world.borrow(), "RightHand").is_none());
        no_errors(&host);
    }
}
