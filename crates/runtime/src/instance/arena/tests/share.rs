use super::*;
use crate::instance::ecs::{ComponentDef, FieldDef, FieldValue};

fn folder(arena: &mut InstanceArena, name: &str) -> InstanceId {
    arena.allocate(ClassId::Folder, name, InstanceComponent::None)
}

#[test]
fn shared_nodes_use_copy_on_write() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    let child = folder(&mut arena, "Child");
    let other = folder(&mut arena, "Other");
    arena.set_parent(child, Some(root)).unwrap();
    arena.set_parent(other, Some(root)).unwrap();
    arena.drain_events();

    let copy = arena.share();
    assert!(arena.differences(&copy).is_empty());
    assert!(
        [root, child, other]
            .iter()
            .all(|id| arena.shares_node(&copy, *id))
    );
    copy.check_invariants().unwrap();

    arena.set_name(child, "Renamed".into()).unwrap();
    assert_eq!(
        copy.get(child).unwrap().name,
        "Child",
        "the copy keeps its own"
    );
    let differences = arena.differences(&copy);
    assert_eq!(differences.written, vec![child]);
    assert!(
        arena.shares_node(&copy, other),
        "an untouched sibling stays shared"
    );

    let made = folder(&mut arena, "Made");
    arena.destroy(other).unwrap();
    let differences = arena.differences(&copy);
    assert_eq!(differences.only_here, vec![made]);
    assert_eq!(differences.only_there, vec![other]);
    assert_eq!(copy.differences(&arena).only_here, vec![other]);
    assert!(
        copy.get(other).is_some(),
        "a destroy here leaves the copy's node"
    );
    assert_eq!(copy.len(), 3);
    arena.check_invariants().unwrap();
    copy.check_invariants().unwrap();
}

#[test]
fn child_write_marks_parent_without_copy() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    let child = folder(&mut arena, "Child");
    arena.set_parent(child, Some(root)).unwrap();
    let copy = arena.share();
    let before = arena.mutation_revision(root).unwrap();
    arena.get_mut(child).unwrap().archivable = false;
    assert!(arena.mutation_revision(root).unwrap() > before);
    assert!(
        arena.shares_node(&copy, root),
        "the parent was marked, not copied"
    );
    assert!(!arena.shares_node(&copy, child));
}

#[test]
fn components_are_shared_until_written() {
    let mut arena = InstanceArena::new();
    let (health, _) = arena
        .define_component(ComponentDef::new("Vitality").field(FieldDef::number("Current", 100.0)))
        .unwrap();
    let zombie = folder(&mut arena, "Zombie");
    arena.add_component(zombie, health, &[]).unwrap();
    let copy = arena.share();
    assert!(arena.components_alike(&copy));
    arena
        .set_component_field_named(zombie, health, "Current", FieldValue::Float(40.0))
        .unwrap();
    assert!(!arena.components_alike(&copy));
    assert_eq!(
        copy.component_value(zombie, health, 0),
        Some(FieldValue::Float(100.0)),
        "the copy's row is its own"
    );
    arena
        .set_component_field_named(zombie, health, "Current", FieldValue::Float(100.0))
        .unwrap();
    assert!(arena.components_alike(&copy), "written back to what it was");
}

#[test]
fn saved_alike_ignores_unchanged_writes() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    let copy = arena.share();
    arena.get_mut(root);
    assert_eq!(arena.differences(&copy).written, vec![root]);
    assert!(
        crate::place::saved_alike(&arena, &copy, root),
        "written, not changed"
    );
    arena.set_name(root, "Renamed".into()).unwrap();
    assert!(!crate::place::saved_alike(&arena, &copy, root));
    assert!(!crate::place::saved_alike(
        &arena,
        &InstanceArena::new(),
        root
    ));
}

#[test]
fn terrain_edit_copies_only_modified_tiles() {
    use crate::instance::terrain::TerrainMaterial;
    use crate::instance::terrain::shapes::Shape;
    let mut arena = InstanceArena::new();
    let mut terrain = crate::instance::TerrainComponent::default();
    let reach = glam::IVec2::splat(200);
    crate::terrain::landscape::flat(
        &mut terrain.field,
        -reach,
        reach,
        0.0,
        TerrainMaterial::ROCK,
    );
    let id = arena.allocate(
        ClassId::Terrain,
        "Terrain",
        InstanceComponent::Terrain(Box::new(terrain)),
    );
    let copy = arena.share();
    if let Some(node) = arena.get_mut(id)
        && let InstanceComponent::Terrain(terrain) = &mut node.component
    {
        let ball = Shape::Ball {
            center: glam::Vec3::new(2.0, 100.0, 2.0),
            radius: 0.5,
        };
        crate::terrain::edit::fill(&mut terrain.field, &ball, Some(TerrainMaterial::GRASS));
    }
    let field = |arena: &InstanceArena| match &arena.get(id).unwrap().component {
        InstanceComponent::Terrain(terrain) => terrain.field.clone(),
        _ => unreachable!(),
    };
    assert!(!arena.shares_node(&copy, id));
    let (edited, whole) = (field(&arena), field(&copy));
    let copied = edited.bytes_not_shared_with(&whole);
    assert!(copied > 0 && copied * 10 < whole.bytes(), "copied {copied}");
    assert!(!crate::place::saved_alike(&arena, &copy, id));
}

#[test]
fn shared_document_load_skips_writes() {
    let mut world = crate::world::World::new_with_context(crate::datamodel::RuntimeContext::Studio);
    let world_root = world.world_root_id();
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    for parent in [world_root, world_root, storage] {
        let part = world.spawn(crate::world_api::Object::block());
        world
            .instances_mut()
            .set_parent(part, Some(parent))
            .unwrap();
    }
    let mut document = world.instances().share();
    crate::world::settle_world_membership(&mut document, world_root);
    let document = document.share();
    let viewport = crate::world::World::from_instance_arena(
        crate::datamodel::RuntimeContext::Studio,
        document.share(),
    )
    .unwrap();
    let differences = viewport.instances().differences(&document);
    assert!(
        differences.is_empty(),
        "a viewport's world shares the whole document: {differences:?}"
    );
}

#[test]
fn differences_track_writes_between_queries() {
    let mut arena = InstanceArena::new();
    let first = folder(&mut arena, "First");
    let second = folder(&mut arena, "Second");
    arena.drain_events();
    let copy = arena.share();

    arena.set_name(first, "One".into()).unwrap();
    assert_eq!(arena.differences(&copy).written, vec![first]);
    assert_eq!(arena.differences(&copy).written, vec![first]);

    arena.set_name(second, "Two".into()).unwrap();
    assert_eq!(arena.differences(&copy).written, vec![first, second]);

    let made = folder(&mut arena, "Made");
    assert_eq!(arena.differences(&copy).only_here, vec![made]);
    assert_eq!(copy.differences(&arena).only_there, vec![made]);
}

#[test]
fn system_fonts_mark_only_text_of_their_arena() {
    use crate::gui::{GuiObjectComponent, GuiObjectKind};

    let marked = |arena: &mut InstanceArena| {
        let component = GuiObjectComponent::new(GuiObjectKind::TextLabel);
        let id = arena.allocate(
            ClassId::TextLabel,
            "Label",
            InstanceComponent::GuiObject(component),
        );
        let InstanceComponent::GuiObject(gui) = &arena.get(id).unwrap().component else {
            panic!("a label is a GUI object");
        };
        gui.text.as_ref().unwrap().system_font
    };
    let mut game = InstanceArena::new();
    let mut interface = InstanceArena::new();
    interface.use_system_fonts();
    assert!(!marked(&mut game));
    assert!(marked(&mut interface));
    assert!(marked(&mut interface.share()));
}
