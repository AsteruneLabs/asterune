use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::native::Role;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;

use super::character_clips::{ASTRA_TWIN, SCRIPT, shipped_names};
use crate::test_support::no_game;

fn registered(world: &WorldRef) -> Vec<String> {
    let world = world.borrow();
    let service = world.data_model.get_service(ClassId::Animations).unwrap();
    let Some(InstanceComponent::Animations(clips)) =
        world.node(service).map(|node| &node.component)
    else {
        panic!("no Animations service");
    };
    let mut keys: Vec<String> = clips.clips.keys().cloned().collect();
    keys.sort();
    keys
}

fn expected() -> Vec<String> {
    let mut keys: Vec<String> = shipped_names()
        .into_iter()
        .map(|name| format!("clip://character/{name}"))
        .collect();
    keys.sort();
    keys
}

#[test]
fn package_registers_clips_once() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .install_game(Role::Client, &[SCRIPT], no_game)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "Clips").unwrap();
    assert!(
        registered(&world).is_empty(),
        "nothing before the first frame"
    );
    host.step(1.0 / 60.0);
    assert_eq!(registered(&world), expected());
    let sequences = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::KeyframeSequence)
        .count();
    host.step(1.0 / 60.0);
    let again = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::KeyframeSequence)
        .count();
    assert_eq!(sequences, again, "registered once");
}

#[test]
fn astra_registers_clips_once() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "Clips").unwrap();
    host.run(ASTRA_TWIN, "Clips").unwrap();
    assert_eq!(registered(&world), expected());
}

#[test]
fn project_override_registers_clips_once() {
    let native = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    native
        .borrow_mut()
        .install_game(Role::Client, &[SCRIPT], no_game)
        .unwrap();
    let host = ScriptHost::new_client(native.clone(), "Clips").unwrap();
    host.step(1.0 / 60.0);
    let sequences = |world: &WorldRef| {
        world
            .borrow()
            .instances()
            .iter()
            .filter(|node| node.class == ClassId::KeyframeSequence)
            .count()
    };
    let native_sequences = sequences(&native);

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    {
        let mut world = world.borrow_mut();
        crate::test_support::keep_copy(&mut world, "@asterune/character", "Shared/Clips");
        world
            .install_game(Role::Client, &[SCRIPT], no_game)
            .unwrap();
        asterune_game_core::game::mount_packages(
            &mut world,
            &[asterune_game_core::game::bundled_package("@asterune/character", &[]).unwrap()],
        );
        world.add_player(1, "Viewer");
        world.set_local_player_id(Some(1));
    }
    let host = ScriptHost::new_client(world.clone(), "Clips").unwrap();
    host.set_local_player_id(1);
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    crate::test_support::no_errors(&host);
    assert_eq!(registered(&world), expected());
    assert_eq!(
        sequences(&world),
        native_sequences,
        "the scene was read once, by the Astra copy"
    );
}
