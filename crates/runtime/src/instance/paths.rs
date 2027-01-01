use super::{InstanceArena, InstanceId};

pub fn resolve_path(arena: &InstanceArena, root: InstanceId, path: &str) -> Option<InstanceId> {
    let mut id = root;
    for part in path.split('/') {
        id = arena.find_first_child(id, part, false)?;
    }
    (id != root).then_some(id)
}

pub fn instance_path(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> Option<String> {
    let mut names = Vec::new();
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if current == root {
            names.reverse();
            return (!names.is_empty()).then(|| names.join("/"));
        }
        let node = arena.get(current)?;
        names.push(node.name.clone());
        cursor = node.parent;
    }
    None
}
