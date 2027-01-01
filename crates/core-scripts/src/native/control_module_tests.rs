use asterune_game_core::WorldRef;
use asterune_game_core::input::{InputEvent, THUMBSTICK1, gamepad_input_type};
use asterune_game_core::input_actions::InputAssets;
use asterune_game_core::native::Role;
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, run_frame};
use asterune_game_core::world::World;
use asterune_game_core::world_api::Vec3;

use crate::test_support::no_game;

const INPUT: &str = include_str!("../../../../engine/packages/asterune/character/input.json");

struct Client(WorldRef);

impl FrameHost for Client {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.0
    }

    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

impl Client {
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            let mut frame = Frame::new(1.0 / 60.0, Role::Client);
            run_frame(self, &mut frame);
        }
    }

    fn walking(&self, player: i64) -> Vec3 {
        let world = self.0.borrow();
        let body = world.controlled_by(player).expect("a body");
        world
            .object(body)
            .and_then(|object| object.movement())
            .expect("a Movement")
            .input
            .direction
    }

    fn stick(&self, pad: u8) {
        self.0.borrow_mut().dispatch_input(
            InputEvent {
                input_type: gamepad_input_type(pad),
                state: 1,
                key_code: THUMBSTICK1,
                position: Vec3::new(0.0, 1.0, 0.0),
                delta: Vec3::ZERO,
            },
            false,
        );
    }
}

#[test]
fn gamepad_controls_only_assigned_player() {
    let world = WorldRef::new(World::new_with_context(
        asterune_game_core::datamodel::RuntimeContext::Client,
    ));
    {
        let mut world = world.borrow_mut();
        world.add_player_with_body(1, "One", Vec3::ZERO);
        world.set_local_player_id(Some(1));
        world.set_input_assets(
            InputAssets::from_json(INPUT, Some("@asterune/character"), "input.json").unwrap(),
        );
        world
            .install_game(Role::Client, &[super::control_module::SCRIPT], no_game)
            .unwrap();
    }
    let mut client = Client(world.clone());
    let frames = |client: &mut Client, count: usize| client.frames(count);
    frames(&mut client, 2);
    client.stick(1);
    frames(&mut client, 1);
    assert_eq!(
        client.walking(1),
        Vec3::Z,
        "alone, any pad walks player one"
    );
    client.stick(1);
    {
        let mut world = world.borrow_mut();
        world.dispatch_input(
            InputEvent {
                input_type: gamepad_input_type(1),
                state: 1,
                key_code: THUMBSTICK1,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            },
            false,
        );
    }
    frames(&mut client, 1);
    let two = world.borrow_mut().add_local_player(1, Some("Two")).unwrap();
    {
        let mut world = world.borrow_mut();
        let body = world
            .add_body("Two", Vec3::new(20.0, 0.0, 0.0), false)
            .unwrap();
        world.control(two, Some(body)).unwrap();
    }
    frames(&mut client, 2);
    client.stick(1);
    frames(&mut client, 1);
    assert_eq!(
        client.walking(1),
        Vec3::ZERO,
        "player two's pad never walks player one"
    );
    assert_eq!(client.walking(two), Vec3::Z, "it walks player two");
}
