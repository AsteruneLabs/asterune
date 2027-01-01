use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::{DataModel, RuntimeContext};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceEventKind};
use asterune_game_core::place::{load_place, save_place};

use asterune_game_core::{ScriptHost, World};
use glam::Vec3;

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
fn arena_parenting_order_and_cycles() {
    let mut arena = InstanceArena::new();
    let root = arena.allocate(ClassId::DataModel, "game", InstanceComponent::None);
    let folder = arena.allocate(ClassId::Folder, "Folder", InstanceComponent::None);
    let child = arena.allocate(
        ClassId::Object,
        "Model",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_parent(folder, Some(root)).unwrap();
    arena.drain_events();
    arena.set_parent(child, Some(folder)).unwrap();
    assert_eq!(arena.children(folder), vec![child]);
    assert!(arena.is_descendant_of(child, root));
    assert!(arena.set_parent(root, Some(child)).is_err());
    let events = arena.drain_events();
    assert!(
        events
            .iter()
            .any(|event| event.target == folder
                && event.kind == InstanceEventKind::ChildAdded(child))
    );
    assert!(events.iter().any(|event| event.target == root
        && matches!(&event.kind, InstanceEventKind::DescendantsAdded(moved) if moved.contains(&child))));
    assert_eq!(arena.full_name(child).as_deref(), Some("Folder.Model"));
}

#[test]
fn service_visibility_by_context() {
    let client = DataModel::new(RuntimeContext::Client);
    assert!(client.get_service(ClassId::Server).is_none());
    assert!(client.get_service(ClassId::Input).is_some());
    let server = DataModel::new(RuntimeContext::Server);
    assert!(server.get_service(ClassId::Server).is_some());
    assert!(server.get_service(ClassId::Input).is_some());
    assert!(server.get_service(ClassId::Network).is_some());
    assert!(client.get_service(ClassId::Network).is_some());
    let object = server.reflection.class("Object").unwrap();
    assert!(object.creatable);
    assert_eq!(
        server.reflection.member("Object", "Name").unwrap().name,
        "Name"
    );
}

#[test]
fn instances_share_lua_tree() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    run_checked(
        &host,
        r#"
        local model=Instance.new("Object"); model.Name="Stage"; model.Position=Vector3.new(4,2,1); model.Parent=world
        local folder=Instance.new("Folder",model); folder.Name="Config"
        folder:SetAttribute("Speed", 16)
        local part=Object.block({Position=Vector3.new(4,2,1), Size=Vector3.new(2,2,2), Parent=model})
        model:PivotTo(Transform.new(8,3,2)*Transform.Angles(0,0.5,0))
        folder:GetAttributeChangedSignal("Speed"):Connect(function() part.Name="ChangedPart" end)
        folder:SetAttribute("Speed", 20)
        assert(model:FindFirstChild("Config")==folder)
        assert(model:FindFirstChildWhichIsA("Object",true)==part)
        assert(folder:GetAttribute("Speed")==20 and folder:GetFullName()=="World.Stage.Config")
        local _, size = model:GetBoundingBox()
        assert(math.abs(size.X - 2) < 1e-4, `GetBoundingBox answers with the size GetModelSize used to: {size}`)
    "#,
        "datamodel",
    );
    host.step(1.0 / 60.0);
    let world = world.borrow();
    assert_eq!(world.drawables().count(), 1);
    let part = world.drawables().next().unwrap();
    assert_eq!(world.node(part.id).unwrap().name, "ChangedPart");
    assert!(
        part.world
            .position
            .abs_diff_eq(Vec3::new(8.0, 3.0, 2.0), 1e-5)
    );
}

#[test]
fn place_round_trip_preserves_transform() {
    let mut world = World::new();
    let id = world.spawn(asterune_game_core::world_api::Object::block().transform(
        asterune_game_core::world_api::Transform::new(
            Vec3::new(1.0, 2.0, 3.0),
            glam::Quat::from_rotation_y(0.75),
        ),
    ));
    world.set_instance_parent(id, Some(world.world_root_id()));
    let json = save_place(world.instances()).unwrap();
    let arena = load_place(&json).unwrap();
    let node = arena.get(id).unwrap();
    let pose = arena.world_pose(id).expect("an Object");
    assert!(pose.position.abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-6));
    assert!(
        pose.rotation
            .abs_diff_eq(glam::Quat::from_rotation_y(0.75), 1e-6)
    );
    assert_eq!(node.parent, Some(world.world_root_id()));
}

#[test]
fn instance_guids_unique_and_readable() {
    let mut arena = InstanceArena::new();
    let a = arena.allocate(ClassId::Folder, "A", InstanceComponent::None);
    let b = arena.allocate(ClassId::Folder, "B", InstanceComponent::None);
    let ga = arena.guid(a).unwrap().clone();
    let gb = arena.guid(b).unwrap().clone();
    assert_ne!(ga.index, gb.index);
    assert_eq!(ga.scope, gb.scope);
    let id1 = arena.debug_id(a).unwrap();
    let id2 = arena.debug_id(a).unwrap();
    assert_eq!(id1, id2);
    assert!(id1.ends_with(&format!("_{}", ga.index)));
}

#[test]
fn parent_lock_blocks_reparent() {
    use asterune_game_core::instance::ArenaError;
    let mut arena = InstanceArena::new();
    let root = arena.allocate(ClassId::DataModel, "game", InstanceComponent::None);
    let other = arena.allocate(ClassId::Folder, "Other", InstanceComponent::None);
    let locked = arena.allocate(ClassId::Folder, "Locked", InstanceComponent::None);
    arena.set_parent(locked, Some(root)).unwrap();
    arena.set_parent(other, Some(root)).unwrap();
    arena.set_parent_locked(locked, true).unwrap();
    assert_eq!(
        arena.set_parent(locked, Some(other)),
        Err(ArenaError::ParentLocked)
    );
    assert_eq!(arena.get(locked).unwrap().parent, Some(root));
    arena.destroy(locked).unwrap();
    assert!(arena.get(locked).is_none());
}

#[test]
fn save_filter_omits_services() {
    use asterune_game_core::instance::SaveFilter;
    use asterune_game_core::place::save_place_filtered;
    let world = World::new();
    let all = save_place_filtered(world.instances(), SaveFilter::SaveAll).unwrap();
    let world_only = save_place_filtered(world.instances(), SaveFilter::SaveWorld).unwrap();
    assert!(all.contains("Audio"));
    assert!(!world_only.contains("\"Audio\""));
}

#[test]
fn typed_child_accessor_indexes_by_class() {
    let mut arena = InstanceArena::new();
    let root = arena.allocate(
        ClassId::Object,
        "Model",
        InstanceComponent::Object(Default::default()),
    );
    let f0 = arena.allocate(ClassId::Folder, "F0", InstanceComponent::None);
    let f1 = arena.allocate(ClassId::Folder, "F1", InstanceComponent::None);
    let cfg = arena.allocate(ClassId::Script, "Cfg", InstanceComponent::None);
    arena.set_parent(f0, Some(root)).unwrap();
    arena.set_parent(cfg, Some(root)).unwrap();
    arena.set_parent(f1, Some(root)).unwrap();
    assert_eq!(arena.typed_child(root, ClassId::Folder, 0), Some(f0));
    assert_eq!(arena.typed_child(root, ClassId::Folder, 1), Some(f1));
    assert_eq!(arena.typed_child(root, ClassId::Folder, 2), None);
    assert_eq!(arena.typed_child(root, ClassId::Script, 0), Some(cfg));
}
