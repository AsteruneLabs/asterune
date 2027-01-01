use std::collections::{BTreeSet, HashMap};

use asterune_core_scripts as core_scripts;
use asterune_core_scripts::{
    CoreOverlay, CoreOverride, CoreRoot, CoreScriptDefault, OVERLAY_ATTRIBUTE, OverlayState,
    defaults, defaults_except,
};
use asterune_game_core::instance::{
    ClassId, GuiLayerComponent, InstanceArena, InstanceComponent, InstanceId, InstanceOrigin,
    ScriptComponent,
};
use asterune_game_core::reflection::Variant;

use crate::text::{Policy, tr};

pub(crate) fn engine_ui(arena: &InstanceArena, root: InstanceId) -> Option<InstanceId> {
    arena.children(root).into_iter().find(|id| {
        arena
            .get(*id)
            .is_some_and(|node| node.class == ClassId::EngineUI)
    })
}

fn ensure_root(arena: &mut InstanceArena, engine_ui: InstanceId, root: CoreRoot) -> InstanceId {
    if let Some(existing) = arena.find_first_child(engine_ui, root.name(), false) {
        return existing;
    }
    let id = match root {
        CoreRoot::CoreScripts => {
            arena.allocate(ClassId::Folder, root.name(), InstanceComponent::None)
        }
        CoreRoot::AstGui => arena.allocate(
            ClassId::ScreenGui,
            root.name(),
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        ),
    };
    let _ = arena.set_parent(id, Some(engine_ui));
    id
}

pub(crate) struct Placement {
    pub(crate) engine_ui: InstanceId,
    pub(crate) roots: HashMap<CoreRoot, InstanceId>,
    pub(crate) found: HashMap<&'static str, InstanceId>,
    pub(crate) by_id: HashMap<InstanceId, usize>,
    pub(crate) rows: Vec<CoreScriptDefault>,
}

impl Placement {
    pub fn row_of(&self, id: InstanceId) -> Option<&CoreScriptDefault> {
        self.by_id.get(&id).map(|index| &self.rows[*index])
    }

    fn row_by_id(&self, core_id: &str) -> Option<&CoreScriptDefault> {
        self.rows.iter().find(|row| row.id == core_id)
    }

    fn parent_of(&self, row: &CoreScriptDefault) -> Option<InstanceId> {
        match row.parent {
            None => self.roots.get(&row.root).copied(),
            Some(parent) => self
                .rows
                .iter()
                .find(|candidate| candidate.root == row.root && candidate.name == parent)
                .and_then(|parent| self.found.get(parent.id).copied()),
        }
    }
}

pub(crate) fn place(arena: &InstanceArena, root: InstanceId) -> Option<Placement> {
    let engine_ui = engine_ui(arena, root)?;
    let rows = defaults();
    let mut roots = HashMap::new();
    for kind in [CoreRoot::CoreScripts, CoreRoot::AstGui] {
        if let Some(id) = arena.find_first_child(engine_ui, kind.name(), false) {
            roots.insert(kind, id);
        }
    }
    let mut found: HashMap<&'static str, InstanceId> = HashMap::new();
    let mut by_id: HashMap<InstanceId, usize> = HashMap::new();
    let mut progress = true;
    while progress {
        progress = false;
        for (index, row) in rows.iter().enumerate() {
            if found.contains_key(row.id) {
                continue;
            }
            let under = match row.parent {
                None => roots.get(&row.root).copied(),
                Some(parent) => rows
                    .iter()
                    .find(|candidate| candidate.root == row.root && candidate.name == parent)
                    .and_then(|parent| found.get(parent.id).copied()),
            };
            let Some(under) = under else {
                continue;
            };
            if let Some(id) = arena.find_first_child(under, row.name, false) {
                found.insert(row.id, id);
                by_id.insert(id, index);
                progress = true;
            }
        }
    }
    Some(Placement {
        engine_ui,
        roots,
        found,
        by_id,
        rows,
    })
}

pub fn overlay(arena: &InstanceArena, root: InstanceId) -> CoreOverlay {
    overlay_state(arena, root)
        .known()
        .cloned()
        .unwrap_or_default()
}

pub fn overlay_state(arena: &InstanceArena, root: InstanceId) -> OverlayState {
    engine_ui(arena, root).map_or(OverlayState::Absent, |engine_ui| {
        CoreOverlay::state(arena, engine_ui)
    })
}

pub fn overlay_refusal(arena: &InstanceArena, root: InstanceId) -> Option<String> {
    overlay_state(arena, root).refusal()
}

pub fn install(arena: &mut InstanceArena, root: InstanceId) {
    if let Some(engine_ui) = engine_ui(arena, root)
        && matches!(
            CoreOverlay::state(arena, engine_ui),
            OverlayState::Unsupported { .. }
        )
    {
        tracing::warn!(
            "EngineUI.{OVERLAY_ATTRIBUTE} was written by a newer version of Asterune; core scripts are read-only"
        );
        return;
    }
    let engine_ui = match engine_ui(arena, root) {
        Some(id) => id,
        None => {
            let id = arena.allocate(ClassId::EngineUI, "EngineUI", InstanceComponent::None);
            let _ = arena.set_parent(id, Some(root));
            id
        }
    };
    let deleted = CoreOverlay::read(arena, engine_ui)
        .map(|overlay| overlay.deleted_set())
        .unwrap_or_default();
    install_rows(arena, engine_ui, &defaults_except(&deleted));
}

fn install_rows(arena: &mut InstanceArena, engine_ui: InstanceId, rows: &[CoreScriptDefault]) {
    let mut roots: HashMap<CoreRoot, InstanceId> = HashMap::new();
    let mut placed: HashMap<(CoreRoot, &'static str), InstanceId> = HashMap::new();
    let mut remaining: Vec<&CoreScriptDefault> = rows.iter().collect();
    loop {
        let before = remaining.len();
        remaining.retain(|row| {
            let under = match row.parent {
                None => *roots
                    .entry(row.root)
                    .or_insert_with(|| ensure_root(arena, engine_ui, row.root)),
                Some(parent) => match placed.get(&(row.root, parent)) {
                    Some(id) => *id,
                    None => return true,
                },
            };
            let id = arena
                .find_first_child(under, row.name, false)
                .unwrap_or_else(|| {
                    let id = arena.allocate(
                        row.class,
                        row.name,
                        InstanceComponent::Script(ScriptComponent {
                            source: row.source.to_owned(),
                            disabled: false,
                            runs_on: row.runs_on,
                            starts_early: false,
                            cooked: None,
                        }),
                    );
                    let _ = arena.set_origin(id, InstanceOrigin::EngineDefault);
                    let _ = arena.set_parent(id, Some(under));
                    id
                });
            placed.insert((row.root, row.name), id);
            false
        });
        if remaining.is_empty() || remaining.len() == before {
            break;
        }
    }
}

pub(crate) fn matches_default(
    arena: &InstanceArena,
    id: InstanceId,
    row: &CoreScriptDefault,
) -> bool {
    let Some(node) = arena.get(id) else {
        return false;
    };
    if node.class != row.class || node.name != row.name {
        return false;
    }
    if !is_plain(arena, id) {
        return false;
    }
    match &node.component {
        InstanceComponent::Script(script) => !script.disabled && script.source == row.source,
        _ => false,
    }
}

pub(crate) fn is_plain(arena: &InstanceArena, id: InstanceId) -> bool {
    arena
        .get(id)
        .is_some_and(|node| node.attributes.is_empty() && node.tags.is_empty() && node.archivable)
}

pub fn pruned(arena: &InstanceArena, root: InstanceId) -> Vec<InstanceId> {
    let Some(placement) = place(arena, root) else {
        return Vec::new();
    };
    let engine_ui = placement.engine_ui;
    let mut pruned: BTreeSet<InstanceId> = BTreeSet::new();
    fn visit(
        arena: &InstanceArena,
        id: InstanceId,
        placement: &Placement,
        is_root: bool,
        pruned: &mut BTreeSet<InstanceId>,
    ) -> bool {
        let mut all = true;
        for child in arena.children(id) {
            if !visit(arena, child, placement, false, pruned) {
                all = false;
            }
        }
        let own = if is_root {
            is_plain(arena, id)
        } else {
            placement
                .row_of(id)
                .is_some_and(|row| matches_default(arena, id, row))
        };
        if own && all {
            pruned.insert(id);
            true
        } else {
            false
        }
    }
    let mut whole = is_plain(arena, engine_ui);
    for child in arena.children(engine_ui) {
        let is_root = placement.roots.values().any(|id| *id == child);
        let child_pruned = if is_root {
            visit(arena, child, &placement, true, &mut pruned)
        } else {
            false
        };
        if !child_pruned {
            whole = false;
        }
    }
    if whole {
        return vec![engine_ui];
    }
    pruned
        .iter()
        .copied()
        .filter(|id| {
            arena
                .get(*id)
                .and_then(|node| node.parent)
                .is_none_or(|parent| !pruned.contains(&parent))
        })
        .collect()
}

fn derive_overlay(
    arena: &InstanceArena,
    placement: &Placement,
    previous: &CoreOverlay,
) -> CoreOverlay {
    let mut overlay = CoreOverlay::new();
    for row in &placement.rows {
        match placement.found.get(row.id) {
            None => {
                if placement.parent_of(row).is_some() {
                    overlay.deleted.push(row.id.to_owned());
                }
            }
            Some(id) if !matches_default(arena, *id, row) => {
                let record =
                    previous
                        .overrides
                        .get(row.id)
                        .cloned()
                        .unwrap_or_else(|| CoreOverride {
                            base_hash: core_scripts::source_hash(row.source),
                            base_source: row.source.to_owned(),
                        });
                overlay.overrides.insert(row.id.to_owned(), record);
            }
            Some(_) => {}
        }
    }
    overlay
}

pub(crate) fn sync_overlay(arena: &mut InstanceArena, root: InstanceId) -> bool {
    let Some(placement) = place(arena, root) else {
        return false;
    };
    let engine_ui = placement.engine_ui;
    let previous = match CoreOverlay::state(arena, engine_ui) {
        OverlayState::Known(overlay) => overlay,
        OverlayState::Absent => CoreOverlay::default(),
        OverlayState::Unsupported { .. } => return false,
    };
    let current = match arena.attribute(engine_ui, OVERLAY_ATTRIBUTE) {
        Some(Variant::String(json)) => Some(json.clone()),
        _ => None,
    };
    let overlay = derive_overlay(arena, &placement, &previous);
    let wanted = (!overlay.is_empty()).then(|| overlay.to_json());
    if wanted == current {
        return false;
    }
    let value = wanted.map_or(Variant::Nil, Variant::String);
    arena
        .set_attribute(engine_ui, OVERLAY_ATTRIBUTE, value)
        .is_ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedDefault {
    pub id: String,
    pub name: String,
    pub path: String,
}

pub(crate) fn deleted_defaults(arena: &InstanceArena, root: InstanceId) -> Vec<DeletedDefault> {
    let Some(placement) = place(arena, root) else {
        return Vec::new();
    };
    let previous = overlay(arena, root);
    let derived = derive_overlay(arena, &placement, &previous);
    derived
        .deleted
        .iter()
        .filter_map(|id| {
            if let Some(row) = placement.row_by_id(id) {
                return Some(DeletedDefault {
                    id: row.id.to_owned(),
                    name: row.name.to_owned(),
                    path: row_path(&placement, row),
                });
            }
            None
        })
        .collect()
}

fn row_path(placement: &Placement, row: &CoreScriptDefault) -> String {
    let mut names = vec![row.name];
    let mut at = row.parent;
    while let Some(parent) = at {
        names.push(parent);
        at = placement
            .rows
            .iter()
            .find(|candidate| candidate.root == row.root && candidate.name == parent)
            .and_then(|parent| parent.parent);
    }
    names.push(row.root.name());
    names.push("EngineUI");
    names.reverse();
    names.join("/")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultStatus {
    pub id: String,
    pub changed: bool,
    pub base_is_older: bool,
}

pub(crate) fn default_status(
    arena: &InstanceArena,
    root: InstanceId,
    id: InstanceId,
) -> Option<DefaultStatus> {
    let placement = place(arena, root)?;
    let row = placement.row_of(id)?;
    let changed = !matches_default(arena, id, row);
    let base_is_older = changed
        && overlay(arena, root)
            .overrides
            .get(row.id)
            .is_some_and(|record| record.base_hash != core_scripts::source_hash(row.source));
    Some(DefaultStatus {
        id: row.id.to_owned(),
        changed,
        base_is_older,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultDiff {
    pub id: String,
    pub name: String,
    pub base: String,
    pub current_default: String,
    pub current: String,
}

pub(crate) fn diff_against_default(
    arena: &InstanceArena,
    root: InstanceId,
    id: InstanceId,
) -> Option<DefaultDiff> {
    let placement = place(arena, root)?;
    let row = placement.row_of(id)?;
    let current = match &arena.get(id)?.component {
        InstanceComponent::Script(script) => script.source.clone(),
        _ => return None,
    };
    let base = overlay(arena, root)
        .overrides
        .get(row.id)
        .filter(|record| !record.base_source.is_empty())
        .map(|record| record.base_source.clone())
        .unwrap_or_else(|| row.source.to_owned());
    Some(DefaultDiff {
        id: row.id.to_owned(),
        name: row.name.to_owned(),
        base,
        current_default: row.source.to_owned(),
        current,
    })
}

pub(crate) fn reset_to_default<P: Policy>(
    arena: &mut InstanceArena,
    root: InstanceId,
    id: InstanceId,
) -> anyhow::Result<()> {
    if let Some(refusal) = overlay_refusal(arena, root) {
        anyhow::bail!(refusal);
    }
    let placement = place(arena, root)
        .ok_or_else(|| anyhow::anyhow!("{}", tr!(P, "shell.labels.document_no_engine_ui")))?;
    let row = placement
        .row_of(id)
        .ok_or_else(|| anyhow::anyhow!("{}", tr!(P, "shell.errors.script_not_engine_default")))?;
    let source = row.source.to_owned();
    {
        let node = arena
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("{}", tr!(P, "shell.labels.script_no_longer_exists")))?;
        let InstanceComponent::Script(script) = &mut node.component else {
            anyhow::bail!(
                "{}",
                tr!(P, "shell.errors.name_not_script", name = node.name)
            );
        };
        script.source = source;
        script.disabled = false;
    }
    arena.notify_changed(id, "Source");
    reset_metadata(arena, id);
    Ok(())
}

fn reset_metadata(arena: &mut InstanceArena, id: InstanceId) {
    let attributes: Vec<String> = arena
        .get(id)
        .map(|node| node.attributes.keys().cloned().collect())
        .unwrap_or_default();
    for name in attributes {
        let _ = arena.set_attribute(id, &name, Variant::Nil);
    }
    let _ = arena.remove_all_tags(id);
    if arena.get(id).is_some_and(|node| !node.archivable) {
        if let Some(node) = arena.get_mut(id) {
            node.archivable = true;
        }
        arena.notify_changed(id, "Archivable");
    }
}

pub(crate) fn restore_default<P: Policy>(
    arena: &mut InstanceArena,
    root: InstanceId,
    core_id: &str,
) -> anyhow::Result<InstanceId> {
    if let Some(refusal) = overlay_refusal(arena, root) {
        anyhow::bail!(refusal);
    }
    let placement = place(arena, root)
        .ok_or_else(|| anyhow::anyhow!("{}", tr!(P, "shell.labels.document_no_engine_ui")))?;
    let row = placement.row_by_id(core_id).ok_or_else(|| {
        anyhow::anyhow!(
            "{}",
            tr!(
                P,
                "shell.errors.core_id_not_engine_default",
                core_id = core_id
            )
        )
    })?;
    if placement.found.contains_key(row.id) {
        anyhow::bail!(
            "{}",
            tr!(P, "shell.messages.name_already_document", name = row.name)
        );
    }
    let mut still_deleted = overlay(arena, root).deleted_set();
    still_deleted.remove(core_id);
    install_rows(arena, placement.engine_ui, &defaults_except(&still_deleted));
    place(arena, root)
        .and_then(|placement| placement.found.get(core_id).copied())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    P,
                    "shell.errors.failed_restore_name_parent_missing_document",
                    name = row.name
                )
            )
        })
}

pub fn in_core_tree(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> bool {
    let Some(engine_ui) = engine_ui(arena, root) else {
        return false;
    };
    id == engine_ui || arena.is_descendant_of(id, engine_ui)
}

pub fn tracked(arena: &InstanceArena, root: InstanceId) -> BTreeSet<InstanceId> {
    let mut ids = BTreeSet::new();
    let Some(engine_ui) = engine_ui(arena, root) else {
        return ids;
    };
    ids.insert(engine_ui);
    for name in [CoreRoot::CoreScripts.name(), CoreRoot::AstGui.name()] {
        if let Some(id) = arena.find_first_child(engine_ui, name, false) {
            ids.insert(id);
            let mut stack = arena.children(id);
            while let Some(next) = stack.pop() {
                ids.insert(next);
                stack.extend(arena.children(next));
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests;
