use std::sync::Arc;

use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::providers::files::MemoryFiles;
use asterune_game_core::providers::system::ScriptedSystem;
use asterune_game_core::world::World;
use asterune_game_core::world_api::{FileRoot, FilesMut, WorldEdit};
use serde_json::json;

use super::saves::{self, WriteOptions};

fn world() -> WorldRef {
    let mut world = World::new_with_context(RuntimeContext::Client);
    world.use_system_providers(
        Arc::new(MemoryFiles::new()),
        Arc::new(ScriptedSystem::new()),
    );
    WorldRef::new(world)
}

fn info(world: &WorldRef, slot: &str, title: &str, saved: f64) {
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    let at = FilesMut::at(FileRoot::Saves, &format!("slots/{slot}/info.json")).unwrap();
    let bytes = serde_json::to_vec(&json!({ "Title": title, "Saved": saved })).unwrap();
    scene.files().write(&at, &bytes).unwrap();
}

#[test]
fn slots_list_newest_first() {
    let world = world();
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        for slot in ["a", "b", "c"] {
            saves::write(&mut scene, slot, &json!(slot), WriteOptions::default()).unwrap();
        }
    }
    info(&world, "a", "A", 200.0);
    info(&world, "b", "B", 300.0);
    info(&world, "c", "C", 100.0);
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    let listed: Vec<(String, String, f64)> = saves::list_slots(&mut scene)
        .unwrap()
        .into_iter()
        .map(|slot| (slot.slot, slot.title, slot.saved))
        .collect();
    assert_eq!(
        listed,
        [
            ("b".into(), "B".into(), 300.0),
            ("a".into(), "A".into(), 200.0),
            ("c".into(), "C".into(), 100.0)
        ]
    );
}

#[test]
fn slot_names_stay_in_slots_folder() {
    let world = world();
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    for bad in ["", "../escape", "a/b", "dot.json", &"x".repeat(65)] {
        assert!(
            saves::write(&mut scene, bad, &json!(1), WriteOptions::default()).is_err(),
            "{bad:?}"
        );
    }
    assert_eq!(saves::read(&mut scene, "missing").unwrap(), None);
    assert!(!saves::delete(&mut scene, "missing").unwrap());
}

#[cfg(feature = "astra")]
mod astra {
    use asterune_game_core::scripting::ScriptHost;
    use asterune_game_core::world::WindowRequest;

    use super::*;
    use crate::test_support::no_errors;

    fn host(world: &WorldRef) -> ScriptHost {
        asterune_game_core::game::mount_packages(
            &mut world.borrow_mut(),
            &[asterune_game_core::game::bundled_package(saves::PACKAGE, &[]).unwrap()],
        );
        ScriptHost::new_client(world.clone(), "Saves").unwrap()
    }

    #[test]
    fn astra_and_rust_read_each_others_slots() {
        let world = world();
        let host = host(&world);
        host.run(
            r#"
            local Saves = require("@asterune/saves")
            Saves:Write("astra", { Level = 3, Items = { "key" } }, { Title = "From Astra", Thumbnail = "PNG" })
            "#,
            "Client.Write",
        )
        .unwrap();
        no_errors(&host);
        {
            let mut world = world.borrow_mut();
            let mut scene = WorldEdit::new(&mut world);
            assert_eq!(
                saves::read(&mut scene, "astra").unwrap(),
                Some(json!({ "Level": 3, "Items": ["key"] }))
            );
            let slots = saves::list_slots(&mut scene).unwrap();
            assert_eq!(slots.len(), 1);
            assert_eq!(slots[0].title, "From Astra");
            let thumbnail = slots[0].thumbnail.clone().expect("a thumbnail");
            assert_eq!(scene.files().read(&thumbnail).unwrap(), b"PNG");
            let options = WriteOptions {
                title: Some("From Rust".into()),
                thumbnail: None,
            };
            saves::write(&mut scene, "rust", &json!([1, 2]), options).unwrap();
        }
        host.run(
            r#"
            local Saves = require("@asterune/saves")
            local data = Saves:Read("rust")
            assert(data[1] == 1 and data[2] == 2, "Rust's data")
            local titles = {}
            for _, slot in Saves:ListSlots() do
                titles[slot.Slot] = slot.Title
                assert(type(slot.Saved) == "number" and slot.Saved > 1.7e9, "a time")
            end
            assert(titles.astra == "From Astra" and titles.rust == "From Rust")
            assert(Saves:Read("missing") == nil)
            assert(Saves:Delete("astra") and not Saves:Delete("astra"))
            assert(Saves:Read("astra") == nil)
            assert(not pcall(function() Saves:Write("../out", 1) end))
            "#,
            "Client.Read",
        )
        .unwrap();
        no_errors(&host);
    }

    #[test]
    fn astra_write_captures_window_thumbnail() {
        let world = world();
        let host = host(&world);
        host.run(
            r#"
            task.spawn(function()
                require("@asterune/saves"):Write("shot", 7, { Thumbnail = true })
            end)
            "#,
            "Client.Shot",
        )
        .unwrap();
        let requests = world.borrow_mut().drain_window_requests();
        let [WindowRequest::Capture { max_size, reply }] = &requests[..] else {
            panic!("one capture asked: {requests:?}");
        };
        assert_eq!(*max_size, Some(320));
        reply.send(Ok(b"FRAME".to_vec()));
        for _ in 0..20 {
            world.borrow_mut().finish_system_jobs();
            host.step(1.0 / 60.0);
        }
        no_errors(&host);
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let slots = saves::list_slots(&mut scene).unwrap();
        let thumbnail = slots[0].thumbnail.clone().expect("the capture");
        assert_eq!(scene.files().read(&thumbnail).unwrap(), b"FRAME");
        assert_eq!(saves::read(&mut scene, "shot").unwrap(), Some(json!(7)));
    }
}
