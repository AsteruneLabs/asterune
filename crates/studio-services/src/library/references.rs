use super::*;
use asterune_game_core::layout::assets_module::{self, AssetName};

#[derive(Default)]
pub struct SlotCache {
    nodes: HashMap<InstanceId, (std::sync::Weak<InstanceNode>, u64, Rc<[ReflectionSlot]>)>,
}

type ReflectionSlot = reflection::ReferenceSlot;

impl SlotCache {
    pub fn slots(&mut self, arena: &InstanceArena, id: InstanceId) -> Rc<[ReflectionSlot]> {
        let Some(node) = arena.node_handle(id) else {
            return Rc::from([]);
        };
        let revision = node.mutation_revision();
        if let Some((held, at, slots)) = self.nodes.get(&id)
            && *at == revision
            && std::ptr::eq(held.as_ptr(), std::sync::Arc::as_ptr(&node))
        {
            return Rc::clone(slots);
        }
        let slots: Rc<[ReflectionSlot]> = reflection::reference_slots(arena, id).into();
        self.nodes.insert(
            id,
            (
                std::sync::Arc::downgrade(&node),
                revision,
                Rc::clone(&slots),
            ),
        );
        slots
    }

    pub fn trim(&mut self, arena: &InstanceArena) {
        if self.nodes.len() > arena.len() * 2 + 1024 {
            self.nodes.retain(|id, _| arena.get(*id).is_some());
        }
    }
}

pub const SURFACE_MAP: &str = "Renderable.Surface.";

pub fn references(arena: &InstanceArena) -> Vec<(InstanceId, String, String)> {
    references_with(arena, &mut SlotCache::default())
}

pub fn references_with(
    arena: &InstanceArena,
    cache: &mut SlotCache,
) -> Vec<(InstanceId, String, String)> {
    let mut found = Vec::new();
    for node in arena.iter() {
        for (property, value) in node_references(arena, node.id, &cache.slots(arena, node.id)) {
            found.push((node.id, property, value));
        }
    }
    cache.trim(arena);
    found
}

pub fn references_of(arena: &InstanceArena, id: InstanceId) -> Vec<(String, String)> {
    node_references(arena, id, &reflection::reference_slots(arena, id))
}

pub(crate) fn node_references(
    arena: &InstanceArena,
    id: InstanceId,
    slots: &[ReflectionSlot],
) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for slot in slots {
        let value = match &slot.value {
            Variant::ContentId(value) => value,
            Variant::String(value) if reflection::is_material_asset(slot.name) => value,
            _ => continue,
        };
        if value.trim().starts_with(assets::SCHEME) {
            found.push((slot.name.to_owned(), value.trim().to_owned()));
        }
    }
    if let Some(surface) = arena
        .object(id)
        .and_then(|object| object.renderable.as_ref())
        .and_then(|look| look.surface.as_deref())
    {
        for (map, value) in surface.maps() {
            if value.trim().starts_with(assets::SCHEME) {
                found.push((format!("{SURFACE_MAP}{map}"), value.trim().to_owned()));
            }
        }
    }
    found
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptReference {
    Id(String),
    Start(String),
    Name(String),
}

impl ScriptReference {
    pub fn could_name(&self, path: &str) -> bool {
        let path = path.trim_start_matches(assets::SCHEME);
        match self {
            Self::Id(id) | Self::Start(id) => {
                assets::names_entry(id.trim_start_matches(assets::SCHEME), path)
                    || self.begins(path)
            }
            Self::Name(name) => AssetName::of(path).is_named_by(name),
        }
    }

    fn begins(&self, path: &str) -> bool {
        let start = match self {
            Self::Start(start) => start,
            Self::Id(id) if !has_extension(id) && has_extension(path) => id,
            _ => return false,
        };
        let start = start.trim_start_matches(assets::SCHEME);
        assets::canonical_key(path).starts_with(&assets::canonical_key(start))
    }
}

fn has_extension(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
}

fn goes_on(rest: &str) -> bool {
    rest.starts_with(['{', '%'])
        || rest
            .trim_start_matches(['"', '\'', '`', ']'])
            .trim_start()
            .starts_with("..")
}

pub fn script_references(arena: &InstanceArena) -> Vec<(InstanceId, ScriptReference)> {
    let mut found = Vec::new();
    for node in arena.iter() {
        for reference in source_references(arena, node) {
            found.push((node.id, reference));
        }
    }
    found
}

pub(crate) fn source_of<'a>(
    arena: &InstanceArena,
    node: &'a asterune_game_core::instance::InstanceNode,
) -> Option<std::borrow::Cow<'a, str>> {
    let registry = reflection::ReflectionRegistry::standard();
    match &node.component {
        asterune_game_core::instance::InstanceComponent::Script(script) => {
            Some(std::borrow::Cow::Borrowed(script.source.as_str()))
        }
        _ if registry.member(node.class.name(), "Source").is_some() => {
            reflection::slots(arena, node.id)
                .into_iter()
                .find(|slot| slot.name == "Source")
                .and_then(|slot| match slot.value {
                    Variant::String(source) => Some(std::borrow::Cow::Owned(source)),
                    _ => None,
                })
        }
        _ => None,
    }
}

pub(crate) fn source_references(
    arena: &InstanceArena,
    node: &asterune_game_core::instance::InstanceNode,
) -> Vec<ScriptReference> {
    let Some(source) = source_of(arena, node) else {
        return Vec::new();
    };
    if assets_module::is_generated(&source) {
        return Vec::new();
    }
    let mut found: Vec<_> = assets_module::names_in_code(&source)
        .into_iter()
        .map(ScriptReference::Name)
        .collect();
    let mut rest = &*source;
    while let Some(at) = rest.find(assets::SCHEME) {
        let tail = &rest[at..];
        let end = tail
            .char_indices()
            .find(|(index, character)| {
                *index >= assets::SCHEME.len()
                    && !(character.is_alphanumeric()
                        || matches!(character, ' ' | '-' | '_' | '.' | '(' | ')' | '/'))
            })
            .map_or(tail.len(), |(index, _)| index);
        let reference = tail[..end].trim_end();
        if reference.len() > assets::SCHEME.len() {
            let reference = reference.to_owned();
            found.push(if reference.ends_with('/') || goes_on(&tail[end..]) {
                ScriptReference::Start(reference)
            } else {
                ScriptReference::Id(reference)
            });
        }
        rest = &tail[end.max(assets::SCHEME.len())..];
    }
    found
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    pub properties: usize,
    pub scripts: usize,
}

pub fn count_references(arena: &InstanceArena, path: &str) -> Uses {
    let target = format!(
        "{}{}",
        assets::SCHEME,
        path.trim_start_matches(assets::SCHEME)
    );
    Uses {
        properties: references(arena)
            .into_iter()
            .filter(|(_, _, value)| names(value, &target))
            .count(),
        scripts: script_references(arena)
            .into_iter()
            .filter(|(_, reference)| reference.could_name(path))
            .count(),
    }
}

pub fn tally_references(arena: &InstanceArena, paths: &[String]) -> Vec<Uses> {
    tally_references_with(arena, paths, &mut SlotCache::default())
}

pub fn tally_references_with(
    arena: &InstanceArena,
    paths: &[String],
    cache: &mut SlotCache,
) -> Vec<Uses> {
    let properties: Vec<String> = references_with(arena, cache)
        .into_iter()
        .map(|(_, _, value)| value)
        .collect();
    let scripts: Vec<ScriptReference> = script_references(arena)
        .into_iter()
        .map(|(_, reference)| reference)
        .collect();
    tally_of(paths, properties.iter(), scripts.iter())
}

pub fn tally_of<'a>(
    paths: &[String],
    properties: impl Iterator<Item = &'a String>,
    scripts: impl Iterator<Item = &'a ScriptReference>,
) -> Vec<Uses> {
    let mut targets: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        let target = format!(
            "{}{}",
            assets::SCHEME,
            path.trim_start_matches(assets::SCHEME)
        );
        targets
            .entry(assets::canonical_key(&target))
            .or_default()
            .push((index, target.len()));
    }
    let named = |value: &str, mut count: Box<dyn FnMut(usize) + '_>| {
        let value = value.trim();
        let ends = value
            .char_indices()
            .filter(|(_, character)| matches!(character, '/' | '#' | '?'))
            .map(|(at, _)| at)
            .chain(std::iter::once(value.len()));
        for end in ends {
            let Some(found) = targets.get(&assets::canonical_key(&value[..end])) else {
                continue;
            };
            for &(index, length) in found {
                if length == end {
                    count(index);
                }
            }
        }
    };
    let mut tally = vec![Uses::default(); paths.len()];
    for value in properties {
        named(value, Box::new(|index| tally[index].properties += 1));
    }
    let mut names = Vec::new();
    for reference in scripts {
        match reference {
            ScriptReference::Id(id) if has_extension(id) => {
                named(id, Box::new(|index| tally[index].scripts += 1));
            }
            ScriptReference::Id(_) | ScriptReference::Start(_) => {
                for (path, uses) in paths.iter().zip(&mut tally) {
                    uses.scripts += usize::from(reference.could_name(path));
                }
            }
            ScriptReference::Name(name) => names.push(name),
        }
    }
    if !names.is_empty() {
        for (path, uses) in paths.iter().zip(&mut tally) {
            let asset = AssetName::of(path.trim_start_matches(assets::SCHEME));
            uses.scripts += names.iter().filter(|name| asset.is_named_by(name)).count();
        }
    }
    tally
}

pub fn users_of(arena: &InstanceArena, path: &str) -> (Vec<(InstanceId, String)>, Vec<InstanceId>) {
    let target = format!(
        "{}{}",
        assets::SCHEME,
        path.trim_start_matches(assets::SCHEME)
    );
    let properties = references(arena)
        .into_iter()
        .filter(|(_, _, value)| names(value, &target))
        .map(|(id, property, _)| (id, property))
        .collect();
    let mut scripts: Vec<InstanceId> = script_references(arena)
        .into_iter()
        .filter(|(_, reference)| reference.could_name(path))
        .map(|(id, _)| id)
        .collect();
    scripts.dedup();
    (properties, scripts)
}

pub fn rewrite_references(document: &mut StudioDocument, from: &str, to: &str) -> Result<usize> {
    let from = format!(
        "{}{}",
        assets::SCHEME,
        from.trim_start_matches(assets::SCHEME)
    );
    let to = format!(
        "{}{}",
        assets::SCHEME,
        to.trim_start_matches(assets::SCHEME)
    );
    let changes: Vec<(InstanceId, String, String)> = references(document.arena())
        .into_iter()
        .filter(|(_, _, value)| names(value, &from))
        .map(|(id, property, value)| (id, property, format!("{to}{}", &value[from.len()..])))
        .collect();
    if changes.is_empty() {
        return Ok(0);
    }
    let count = changes.len();
    write_references(document, "Update asset references", changes)?;
    Ok(count)
}

pub fn write_references(
    document: &mut StudioDocument,
    label: &str,
    changes: Vec<(InstanceId, String, String)>,
) -> Result<()> {
    document.edit(label, move |arena| {
        for (id, property, value) in changes {
            if let Some(map) = property.strip_prefix(SURFACE_MAP) {
                arena.edit_builtin(
                    id,
                    asterune_game_core::instance::object::ComponentKind::Renderable,
                    |object| {
                        if let Some(held) = object
                            .renderable
                            .as_mut()
                            .and_then(|look| look.surface.as_deref_mut())
                            .and_then(|surface| surface.map_mut(map))
                        {
                            *held = value.clone();
                        }
                    },
                );
                continue;
            }
            let variant = if reflection::is_material_asset(&property) {
                Variant::String(value)
            } else {
                Variant::ContentId(value)
            };
            reflection::write(arena, id, &property, variant).map_err(|error| anyhow!("{error}"))?;
        }
        Ok(())
    })
}
