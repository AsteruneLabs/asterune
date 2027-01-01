use anyhow::{Result, anyhow};
use asterune_game_core::instance::ecs::FieldValue;
use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind};
use asterune_game_core::instance::{InstanceArena, InstanceId};

use crate::document::Document;
use crate::text::Policy;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentName {
    Builtin(ComponentKind),
    User(String),
}

impl ComponentName {
    pub fn parse(name: &str) -> Self {
        ComponentKind::from_saved_key(name)
            .or_else(|| ComponentKind::from_name(name))
            .map_or_else(|| Self::User(name.to_owned()), Self::Builtin)
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Builtin(kind) => kind.name(),
            Self::User(name) => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentClip {
    pub name: String,
    pub value: ClipValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClipValue {
    Builtin(BuiltinComponent),
    User(Vec<(String, FieldValue)>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub things: usize,
    pub brought: Vec<String>,
}

#[derive(Debug)]
pub struct PasteConflict {
    pub name: String,
    pub existing: Vec<InstanceId>,
}

impl std::fmt::Display for PasteConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.existing.len();
        write!(
            f,
            "{count} of them already {} a {}; paste again to overwrite",
            if count == 1 { "has" } else { "have" },
            self.name
        )
    }
}

impl std::error::Error for PasteConflict {}

#[derive(Debug)]
pub struct NeededBy {
    pub name: String,
    pub by: Vec<String>,
}

impl std::fmt::Display for NeededBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} requires {}; remove both to detach it",
            self.by.join(" and "),
            self.name
        )
    }
}

impl std::error::Error for NeededBy {}

fn refusal(arena: &InstanceArena, id: InstanceId, kind: ComponentKind) -> anyhow::Error {
    use asterune_game_core::instance::object::Host;
    let on: Vec<&str> = kind
        .info()
        .on
        .iter()
        .map(|host| match host {
            Host::Object => "an Object",
            Host::Gui => "a GUI element",
            Host::Environment => "an Environment",
            Host::Camera => "a Camera",
            Host::LightingScenario => "a LightingScenario",
            Host::Volume => "an Object with a Volume",
        })
        .collect();
    match arena.get(id) {
        Some(node) => anyhow!(
            "{} cannot host {}: requires {}",
            node.class.name(),
            kind.name(),
            on.join(" or ")
        ),
        None => anyhow!("target instance no longer exists"),
    }
}

fn builtin_dependents(
    arena: &InstanceArena,
    id: InstanceId,
    kind: ComponentKind,
) -> Vec<ComponentKind> {
    let kinds = arena.builtin_kinds(id);
    let object = arena.object(id);
    let mut out: Vec<ComponentKind> = Vec::new();
    let mut frontier = vec![kind];
    while let Some(needed) = frontier.pop() {
        for other in kinds.iter().copied() {
            if other == needed || out.contains(&other) {
                continue;
            }
            let needs = other.info().needs.contains(&needed)
                || (needed == ComponentKind::Volume && other.environment() && object.is_some())
                || (needed == ComponentKind::Geometry
                    && other == ComponentKind::Collider
                    && object
                        .and_then(|object| object.collider.as_ref())
                        .is_some_and(|collider| collider.needs_geometry()));
            if needs {
                out.push(other);
                frontier.push(other);
            }
        }
    }
    out
}

fn user_key(
    arena: &InstanceArena,
    name: &str,
) -> Result<asterune_game_core::instance::ecs::ComponentKey> {
    arena
        .component_key(name)
        .filter(|key| arena.components().definition(*key).is_some())
        .ok_or_else(|| anyhow!("component {name} is not defined in this scene"))
}

fn user_values(
    arena: &InstanceArena,
    id: InstanceId,
    name: &str,
) -> Option<Vec<(String, FieldValue)>> {
    let key = arena.component_key(name)?;
    let def = arena.components().definition(key)?;
    let values = arena.component_values(id, key)?;
    Some(
        def.fields
            .iter()
            .zip(values)
            .map(|(field, value)| (field.name.clone(), value))
            .collect(),
    )
}

fn apply_clip(arena: &mut InstanceArena, id: InstanceId, clip: &ComponentClip) -> Result<bool> {
    match &clip.value {
        ClipValue::Builtin(value) => {
            let kind = value.kind();
            if arena.fresh_builtin(id, kind).is_none() {
                return Err(refusal(arena, id, kind));
            }
            if arena.has_builtin(id, kind)
                && let Some(missing) = value.needs().find(|needed| !arena.has_builtin(id, *needed))
            {
                return Err(anyhow!(
                    "copied {} requires {}, which {} does not have",
                    clip.name,
                    missing.name(),
                    arena
                        .get(id)
                        .map_or("target instance", |node| node.name.as_str()),
                ));
            }
            if arena.replace_builtin(id, value.clone()) {
                Ok(false)
            } else {
                {
                    for needed in kind.with_needs() {
                        if needed != kind && !arena.has_builtin(id, needed) {
                            let fresh = arena
                                .fresh_builtin(id, needed)
                                .ok_or_else(|| refusal(arena, id, needed))?;
                            arena
                                .add_builtin(id, fresh)
                                .map_err(|error| anyhow!("{error}"))?;
                        }
                    }
                    arena
                        .add_builtin(id, value.clone())
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(true)
                }
            }
        }
        ClipValue::User(values) => {
            let key = user_key(arena, &clip.name)?;
            let init: Vec<(&str, FieldValue)> = values
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone()))
                .collect();
            if arena.has_component(id, key) {
                for (name, value) in values {
                    arena
                        .set_component_field_named(id, key, name, value.clone())
                        .map_err(|error| anyhow!("{error}"))?;
                }
                Ok(false)
            } else {
                arena
                    .add_component(id, key, &init)
                    .map_err(|error| anyhow!("{error}"))
            }
        }
    }
}

fn user_dependents(arena: &InstanceArena, id: InstanceId, component: &str) -> Vec<String> {
    arena
        .component_keys_of(id)
        .into_iter()
        .filter_map(|key| {
            let def = arena.components().definition(key)?;
            def.options
                .requires
                .iter()
                .any(|need| need == component)
                .then(|| def.name.clone())
        })
        .collect()
}

fn remove_one(
    arena: &mut InstanceArena,
    id: InstanceId,
    name: &ComponentName,
    with_dependents: bool,
) -> Result<bool> {
    match name {
        ComponentName::Builtin(kind) => {
            if !arena.has_builtin(id, *kind) {
                return Ok(false);
            }
            let dependents = builtin_dependents(arena, id, *kind);
            if !dependents.is_empty() && !with_dependents {
                return Err(NeededBy {
                    name: kind.name().to_owned(),
                    by: dependents
                        .iter()
                        .map(|kind| kind.name().to_owned())
                        .collect(),
                }
                .into());
            }
            for dependent in dependents.iter().rev() {
                arena
                    .remove_builtin(id, *dependent)
                    .map_err(|error| anyhow!("{error}"))?;
            }
            arena
                .remove_builtin(id, *kind)
                .map_err(|error| anyhow!("{error}"))?;
            Ok(true)
        }
        ComponentName::User(component) => {
            let Some(key) = arena.component_key(component) else {
                return Ok(false);
            };
            if !arena.has_component(id, key) {
                return Ok(false);
            }
            let dependents = user_dependents_all(arena, id, component);
            if !dependents.is_empty() && !with_dependents {
                return Err(NeededBy {
                    name: component.clone(),
                    by: dependents,
                }
                .into());
            }
            let mut doomed = dependents;
            doomed.push(component.clone());
            let mut removed = false;
            while !doomed.is_empty() {
                let Some(at) = doomed
                    .iter()
                    .position(|name| user_dependents(arena, id, name).is_empty())
                else {
                    return Err(anyhow!(
                        "circular component dependency involving {}",
                        component
                    ));
                };
                let name = doomed.remove(at);
                if let Some(key) = arena.component_key(&name) {
                    removed |= arena
                        .remove_component(id, key)
                        .map_err(|error| anyhow!("{error}"))?;
                }
            }
            Ok(removed)
        }
    }
}

fn in_dependency_order<T>(mut items: Vec<T>, mut step: impl FnMut(&T) -> Result<()>) -> Result<()> {
    while !items.is_empty() {
        let mut refused = Vec::new();
        let mut last = None;
        let before = items.len();
        for item in items {
            match step(&item) {
                Ok(()) => {}
                Err(error) => {
                    last = Some(error);
                    refused.push(item);
                }
            }
        }
        if refused.len() == before {
            return Err(last.expect("a refusal"));
        }
        items = refused;
    }
    Ok(())
}

fn user_dependents_all(arena: &InstanceArena, id: InstanceId, component: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut next = 0;
    let mut frontier = vec![component.to_owned()];
    while let Some(name) = frontier.get(next).cloned() {
        next += 1;
        for dependent in user_dependents(arena, id, &name) {
            if dependent != component && !all.contains(&dependent) {
                all.push(dependent.clone());
                frontier.push(dependent);
            }
        }
    }
    all
}

impl<P: Policy> Document<P> {
    pub fn add_components(&mut self, ids: &[InstanceId], name: &str) -> Result<Added> {
        let name = ComponentName::parse(name);
        let ids = ids.to_vec();
        self.edit(format!("Add {}", name.name()), move |arena| match &name {
            ComponentName::Builtin(kind) => {
                let mut added = Added::default();
                let mut refused = None;
                for id in ids {
                    if arena.fresh_builtin(id, *kind).is_none() {
                        refused = Some(refusal(arena, id, *kind));
                        continue;
                    }
                    if arena.has_builtin(id, *kind) {
                        continue;
                    }
                    for needed in kind.with_needs() {
                        if arena.has_builtin(id, needed) {
                            continue;
                        }
                        let Some(fresh) = arena.fresh_builtin(id, needed) else {
                            break;
                        };
                        arena
                            .add_builtin(id, fresh)
                            .map_err(|error| anyhow!("{error}"))?;
                        if needed != *kind && !added.brought.iter().any(|b| b == needed.name()) {
                            added.brought.push(needed.name().to_owned());
                        }
                    }
                    added.things += 1;
                }
                match (added.things, refused) {
                    (0, Some(error)) => Err(error),
                    (0, None) => Err(anyhow!(
                        "all selected instances already have {}",
                        kind.name()
                    )),
                    _ => Ok(added),
                }
            }
            ComponentName::User(component) => {
                let key = user_key(arena, component)?;
                let requires: Vec<String> = arena
                    .components()
                    .definition(key)
                    .map(|def| def.options.requires.clone())
                    .unwrap_or_default();
                let mut added = Added::default();
                let mut refused = None;
                for id in ids {
                    if arena.has_component(id, key) {
                        continue;
                    }
                    let before = arena.component_keys_of(id);
                    match arena.add_component(id, key, &[]) {
                        Ok(_) => {
                            added.things += 1;
                            for need in &requires {
                                let had = arena
                                    .component_key(need)
                                    .is_some_and(|need| before.contains(&need));
                                if !had && !added.brought.contains(need) {
                                    added.brought.push(need.clone());
                                }
                            }
                        }
                        Err(error) => refused = Some(error),
                    }
                }
                match (added.things, refused) {
                    (0, Some(error)) => Err(anyhow!("{error}")),
                    (0, None) => Err(anyhow!("all selected instances already have {component}")),
                    _ => Ok(added),
                }
            }
        })
    }

    pub fn remove_components(
        &mut self,
        ids: &[InstanceId],
        name: &str,
        with_dependents: bool,
    ) -> Result<usize> {
        let name = ComponentName::parse(name);
        let ids = ids.to_vec();
        self.edit(format!("Remove {}", name.name()), move |arena| {
            let mut removed = 0;
            for id in ids {
                if remove_one(arena, id, &name, with_dependents)? {
                    removed += 1;
                }
            }
            if removed == 0 {
                return Err(anyhow!("no selected instance has {}", name.name()));
            }
            Ok(removed)
        })
    }

    pub fn reset_components(&mut self, ids: &[InstanceId], name: &str) -> Result<usize> {
        let name = ComponentName::parse(name);
        let ids = ids.to_vec();
        self.edit(format!("Reset {}", name.name()), move |arena| {
            let mut reset = 0;
            for id in ids {
                match &name {
                    ComponentName::Builtin(kind) => {
                        if !arena.has_builtin(id, *kind) {
                            continue;
                        }
                        let Some(fresh) = arena.fresh_builtin(id, *kind) else {
                            continue;
                        };
                        arena.replace_builtin(id, fresh);
                        reset += 1;
                    }
                    ComponentName::User(component) => {
                        let key = user_key(arena, component)?;
                        if !arena.has_component(id, key) {
                            continue;
                        }
                        let defaults: Vec<FieldValue> = arena
                            .components()
                            .definition(key)
                            .map(|def| {
                                def.fields
                                    .iter()
                                    .map(|field| field.default.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        for (index, value) in defaults.into_iter().enumerate() {
                            arena
                                .set_component_field(id, key, index, value)
                                .map_err(|error| anyhow!("{error}"))?;
                        }
                        reset += 1;
                    }
                }
            }
            if reset == 0 {
                return Err(anyhow!("no selected instance has {}", name.name()));
            }
            Ok(reset)
        })
    }

    pub fn copy_component(&self, id: InstanceId, name: &str) -> Result<ComponentClip> {
        let parsed = ComponentName::parse(name);
        let value = match &parsed {
            ComponentName::Builtin(kind) => {
                self.arena.builtin_value(id, *kind).map(ClipValue::Builtin)
            }
            ComponentName::User(component) => {
                user_values(&self.arena, id, component).map(ClipValue::User)
            }
        };
        value
            .map(|value| ComponentClip {
                name: parsed.name().to_owned(),
                value,
            })
            .ok_or_else(|| anyhow!("instance has no {}", parsed.name()))
    }

    pub fn paste_component(
        &mut self,
        ids: &[InstanceId],
        clip: &ComponentClip,
        overwrite: bool,
    ) -> Result<usize> {
        let existing: Vec<InstanceId> = ids
            .iter()
            .copied()
            .filter(|id| self.has_named_component(*id, &clip.name))
            .collect();
        if !overwrite && !existing.is_empty() {
            return Err(PasteConflict {
                name: clip.name.clone(),
                existing,
            }
            .into());
        }
        let clip = clip.clone();
        let ids = ids.to_vec();
        self.edit(format!("Paste {}", clip.name), move |arena| {
            for &id in &ids {
                apply_clip(arena, id, &clip)?;
            }
            Ok(ids.len())
        })
    }

    pub fn transfer_component(
        &mut self,
        from: InstanceId,
        to: &[InstanceId],
        name: &str,
        keep_source: bool,
    ) -> Result<usize> {
        let clip = self.copy_component(from, name)?;
        let targets: Vec<InstanceId> = to.iter().copied().filter(|id| *id != from).collect();
        if targets.is_empty() {
            return Err(anyhow!("drop onto a different instance"));
        }
        let parsed = ComponentName::parse(name);
        let label = format!(
            "{} {}",
            if keep_source { "Copy" } else { "Move" },
            parsed.name()
        );
        self.edit(label, move |arena| {
            for &id in &targets {
                apply_clip(arena, id, &clip)?;
            }
            if !keep_source {
                remove_one(arena, from, &parsed, false)?;
            }
            Ok(targets.len())
        })
    }

    pub fn copy_components(&mut self, rows: &[(InstanceId, String)]) -> Result<usize> {
        let clips = self.clips_of(rows)?;
        Ok(self.take_clips(clips))
    }

    fn clips_of(&self, rows: &[(InstanceId, String)]) -> Result<Vec<ComponentClip>> {
        let clips = rows
            .iter()
            .map(|(id, name)| self.copy_component(*id, name))
            .collect::<Result<Vec<_>>>()?;
        if clips.is_empty() {
            return Err(anyhow!("select a component to copy"));
        }
        Ok(clips)
    }

    fn take_clips(&mut self, clips: Vec<ComponentClip>) -> usize {
        self.clipboard.clear();
        self.component_clipboard = clips;
        self.component_clipboard_revision += 1;
        self.component_clipboard.len()
    }

    pub fn cut_components(&mut self, rows: &[(InstanceId, String)]) -> Result<usize> {
        let clips = self.clips_of(rows)?;
        let rows = rows.to_vec();
        self.edit("Cut components", move |arena| {
            in_dependency_order(rows, |(id, name)| {
                remove_one(arena, *id, &ComponentName::parse(name), false).map(|_| ())
            })
        })?;
        Ok(self.take_clips(clips))
    }

    pub fn component_clipboard(&self) -> &[ComponentClip] {
        &self.component_clipboard
    }

    pub fn component_clipboard_revision(&self) -> u64 {
        self.component_clipboard_revision
    }

    pub fn paste_components(&mut self, ids: &[InstanceId], overwrite: bool) -> Result<usize> {
        let clips = self.component_clipboard.clone();
        if clips.is_empty() {
            return Err(anyhow!("no component on clipboard"));
        }
        if !overwrite
            && let Some(clip) = clips.iter().find(|clip| {
                ids.iter()
                    .any(|id| self.has_named_component(*id, &clip.name))
            })
        {
            return Err(PasteConflict {
                name: clip.name.clone(),
                existing: ids
                    .iter()
                    .copied()
                    .filter(|id| self.has_named_component(*id, &clip.name))
                    .collect(),
            }
            .into());
        }
        let ids = ids.to_vec();
        let label = match clips.as_slice() {
            [one] => format!("Paste {}", one.name),
            _ => "Paste components".to_owned(),
        };
        self.edit(label, move |arena| {
            for &id in &ids {
                in_dependency_order(clips.iter().collect(), |clip| {
                    apply_clip(arena, id, clip).map(|_| ())
                })?;
            }
            Ok(clips.len() * ids.len())
        })
    }

    pub fn remove_component_rows(
        &mut self,
        rows: &[(InstanceId, String)],
        with_dependents: bool,
    ) -> Result<usize> {
        let rows = rows.to_vec();
        let label = match rows.as_slice() {
            [(_, name)] => format!("Remove {name}"),
            _ => "Remove components".to_owned(),
        };
        let removed = self.edit(label, move |arena| {
            let mut removed = 0;
            for (id, name) in &rows {
                if remove_one(arena, *id, &ComponentName::parse(name), with_dependents)? {
                    removed += 1;
                }
            }
            Ok(removed)
        })?;
        self.component_focus.clear();
        Ok(removed)
    }

    pub fn duplicate_focus(&mut self) -> Result<usize> {
        let rows = self.component_focus.clone();
        let owners: Vec<InstanceId> = rows.iter().map(|(id, _)| *id).collect();
        let targets: Vec<InstanceId> = self.selection().filter(|id| !owners.contains(id)).collect();
        if targets.is_empty() {
            return Err(anyhow!(
                "Ctrl-click target instances before duplicating components"
            ));
        }
        let clips = rows
            .iter()
            .map(|(id, name)| self.copy_component(*id, name))
            .collect::<Result<Vec<_>>>()?;
        self.edit("Duplicate components", move |arena| {
            for clip in &clips {
                for &id in &targets {
                    apply_clip(arena, id, clip)?;
                }
            }
            Ok(clips.len() * targets.len())
        })
    }

    pub fn set_component_enabled(
        &mut self,
        ids: &[InstanceId],
        name: &str,
        on: bool,
    ) -> Result<()> {
        let ComponentName::Builtin(kind) = ComponentName::parse(name) else {
            return Err(anyhow!("{name} cannot be enabled or disabled"));
        };
        let Some(enabled) = kind.info().enabled else {
            return Err(anyhow!("{name} cannot be enabled or disabled"));
        };
        let prop = format!("{}.{}", kind.name(), enabled.name);
        let value = asterune_game_core::reflection::Variant::Bool(on != enabled.inverted);
        let ids = ids.to_vec();
        self.batched(
            format!("{} {name}", if on { "Enable" } else { "Disable" }),
            |document| {
                for id in ids {
                    document.set_reflected_property(id, &prop, value.clone())?;
                }
                Ok(())
            },
        )
    }

    pub fn has_named_component(&self, id: InstanceId, name: &str) -> bool {
        match ComponentName::parse(name) {
            ComponentName::Builtin(kind) => self.arena.has_builtin(id, kind),
            ComponentName::User(component) => self
                .arena
                .component_key(&component)
                .is_some_and(|key| self.arena.has_component(id, key)),
        }
    }

    pub fn component_dependents(&self, id: InstanceId, name: &str) -> Vec<String> {
        match ComponentName::parse(name) {
            ComponentName::Builtin(kind) => builtin_dependents(&self.arena, id, kind)
                .into_iter()
                .map(|kind| kind.name().to_owned())
                .collect(),
            ComponentName::User(component) => user_dependents_all(&self.arena, id, &component),
        }
    }
}
