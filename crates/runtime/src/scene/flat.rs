use std::collections::{BTreeMap, BTreeSet};

use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId, InstanceNode};
use crate::reflection::Variant;

pub fn stands_in(node: &InstanceNode) -> bool {
    node.class == ClassId::Folder && node.scene.is_none()
}

pub fn is_worlds_own(arena: &InstanceArena, id: InstanceId) -> bool {
    match arena.get(id).map(|node| (&node.class, &node.component)) {
        Some((ClassId::Camera, _)) => true,
        Some((ClassId::Terrain, InstanceComponent::Terrain(terrain))) => {
            terrain.field.is_empty() && terrain_properties(arena, id) == *FRESH_TERRAIN
        }
        _ => false,
    }
}

fn terrain_properties(
    arena: &InstanceArena,
    id: InstanceId,
) -> Option<crate::serialize::json::Json> {
    let unique_of = |_: InstanceId| Some(1);
    let record = crate::serialize::json::unique_prop_record(arena, id, &unique_of)?;
    crate::serialize::json::scene::instance_object(&record, Some("Terrain"), None, &mut |_, _| {
        crate::blobs::BlobHash::of(&[])
    })
    .ok()?
    .get("properties")
    .cloned()
}

static FRESH_TERRAIN: std::sync::LazyLock<Option<crate::serialize::json::Json>> =
    std::sync::LazyLock::new(|| {
        let mut arena = InstanceArena::new();
        let id = arena.allocate(
            ClassId::Terrain,
            "Terrain",
            InstanceComponent::Terrain(Box::default()),
        );
        terrain_properties(&arena, id)
    });

pub fn flatten(
    arena: &mut InstanceArena,
    world: InstanceId,
    root: InstanceId,
) -> Option<Vec<InstanceId>> {
    let node = arena.get(root)?;
    if node.parent != Some(world) || !stands_in(node) {
        return None;
    }
    let (attributes, tags, uid) = (node.attributes.clone(), node.tags.clone(), node.unique_id);
    let content = arena.children(root);
    move_children(arena, &content, world);
    enter(arena, world, &content, attributes, tags);
    let _ = arena.destroy(root);
    if uid.is_some() {
        let _ = arena.set_unique_id(world, uid);
    }
    Some(content)
}

pub fn instantiate_into(
    arena: &mut InstanceArena,
    template: &super::SceneTemplate,
    world: InstanceId,
    instance: u64,
) -> Result<Vec<InstanceId>, crate::instance::ArenaError> {
    let ids = |from: InstanceId| {
        super::derive_id(instance, template.arena.unique_id(from).unwrap_or_default())
    };
    let mut content = Vec::new();
    for child in template.arena.children(template.root) {
        content.push(arena.graft_with_ids(&template.arena, child, world, &ids)?);
    }
    let (attributes, tags) = template
        .arena
        .get(template.root)
        .map(|root| (root.attributes.clone(), root.tags.clone()))
        .unwrap_or_default();
    enter(arena, world, &content, attributes, tags);
    let _ = arena.set_unique_id(world, Some(ids(template.root)));
    Ok(content)
}

pub fn reroot(
    arena: &mut InstanceArena,
    world: InstanceId,
    key: &str,
    world_uid: u64,
) -> Option<InstanceId> {
    let node = arena.get(world)?;
    let uid = node.unique_id.filter(|uid| *uid != world_uid)?;
    let content: Vec<InstanceId> = arena
        .children(world)
        .into_iter()
        .filter(|id| !is_worlds_own(arena, *id))
        .collect();
    let root = arena.allocate(
        ClassId::Folder,
        super::root_name(key),
        InstanceComponent::None,
    );
    let _ = arena.set_parent(root, Some(world));
    move_children(arena, &content, root);
    let (attributes, tags) = take_own(arena, world);
    take_attributes(arena, root, attributes, tags);
    let _ = arena.set_unique_id(world, Some(world_uid));
    let _ = arena.set_unique_id(root, Some(uid));
    Some(root)
}

pub fn root_node(
    arena: &InstanceArena,
    world: InstanceId,
    name: &str,
) -> (InstanceArena, InstanceId) {
    let mut own = InstanceArena::new();
    let root = own.allocate(ClassId::Folder, name, InstanceComponent::None);
    if let Some(node) = arena.get(world) {
        take_attributes(&mut own, root, node.attributes.clone(), node.tags.clone());
        let _ = own.set_unique_id(root, node.unique_id);
    }
    (own, root)
}

pub fn leave(arena: &mut InstanceArena, world: InstanceId) {
    let _ = take_own(arena, world);
}

fn take_own(
    arena: &mut InstanceArena,
    world: InstanceId,
) -> (BTreeMap<String, Variant>, BTreeSet<String>) {
    let Some(node) = arena.get(world) else {
        return Default::default();
    };
    let (attributes, tags) = (node.attributes.clone(), node.tags.clone());
    for name in attributes.keys() {
        let _ = arena.set_attribute(world, name, Variant::Nil);
    }
    for tag in &tags {
        let _ = arena.remove_tag(world, tag);
    }
    (attributes, tags)
}

fn enter(
    arena: &mut InstanceArena,
    world: InstanceId,
    content: &[InstanceId],
    attributes: BTreeMap<String, Variant>,
    tags: BTreeSet<String>,
) {
    let terrain = |arena: &InstanceArena, id: InstanceId| {
        arena
            .get(id)
            .is_some_and(|node| node.class == ClassId::Terrain)
    };
    if content.iter().any(|id| terrain(arena, *id)) {
        for own in arena.children(world) {
            if terrain(arena, own) && !content.contains(&own) && is_worlds_own(arena, own) {
                let _ = arena.destroy(own);
            }
        }
    }
    leave(arena, world);
    take_attributes(arena, world, attributes, tags);
}

fn move_children(arena: &mut InstanceArena, children: &[InstanceId], to: InstanceId) {
    let before = arena.child_ids(to).len();
    for &child in children.iter().rev() {
        let _ = arena.set_parent_keeping_local(child, Some(to));
    }
    if let Some(node) = arena.get_mut(to)
        && let Some(moved) = node.children.get_mut(before..)
    {
        moved.reverse();
    }
}

fn take_attributes(
    arena: &mut InstanceArena,
    to: InstanceId,
    attributes: BTreeMap<String, Variant>,
    tags: BTreeSet<String>,
) {
    for (name, value) in attributes {
        let _ = arena.set_attribute(to, &name, value);
    }
    for tag in tags {
        let _ = arena.add_tag(to, &tag);
    }
}
