use anyhow::{Result, anyhow};
use asterune_game_core::api;
use asterune_game_core::datamodel::{DataModel, RuntimeContext};
use asterune_game_core::instance::object::Pose;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId, model_import};
use asterune_game_core::serialize::load_astx;
use asterune_mesh_import::ImportPlan;

use super::Document;
use crate::text::{Policy, tr};
use crate::{asset_store, core_scripts, insert};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Imported {
    pub root: InstanceId,
    pub parts: usize,
}

impl<P: Policy> Document<P> {
    pub fn import_origin(&self, parent: InstanceId, offset: glam::Vec3) -> Pose {
        self.arena().frame_of(parent).mul(Pose::at(offset))
    }

    pub fn import_model(
        &mut self,
        plan: &ImportPlan,
        parent: Option<InstanceId>,
        origin: Pose,
    ) -> Result<Imported> {
        let root = P::assets_root();
        if (!plan.textures.is_empty() || plan.environment.is_some()) && root.is_none() {
            return Err(anyhow!(
                "textured model imports need a project assets directory"
            ));
        }
        self.import_model_with_assets(plan, parent, origin, root.as_deref())
    }

    pub fn import_model_with_assets(
        &mut self,
        plan: &ImportPlan,
        parent: Option<InstanceId>,
        origin: Pose,
        assets_root: Option<&std::path::Path>,
    ) -> Result<Imported> {
        let parent = parent.unwrap_or_else(|| self.root());
        if self.arena().get(parent).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "assets.messages.no_valid_parent_model")
            ));
        }
        if plan.report.parts == 0 {
            return Err(anyhow!("{}", tr!(P, "assets.labels.model_no_surfaces")));
        }

        if !plan.textures.is_empty() || plan.environment.is_some() {
            asset_store::import_model_textures::<P>(
                assets_root.ok_or_else(|| {
                    anyhow!("textured model imports need a project assets directory")
                })?,
                plan,
            )?;
        }
        self.place_imported_model(plan, Some(parent), origin)
    }

    pub fn place_imported_model(
        &mut self,
        plan: &ImportPlan,
        parent: Option<InstanceId>,
        origin: Pose,
    ) -> Result<Imported> {
        let parent = parent.unwrap_or_else(|| self.root());
        if self.arena().get(parent).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "assets.messages.no_valid_parent_model")
            ));
        }
        if plan.report.parts == 0 {
            return Err(anyhow!("{}", tr!(P, "assets.labels.model_no_surfaces")));
        }
        let imported = self.edit(format!("Import {}", plan.report.name), move |arena| {
            let grafted = model_import::graft_plan(arena, plan, parent, origin)
                .ok_or_else(|| anyhow!("{}", tr!(P, "assets.errors.failed_add_model_place")))?;
            model_import::apply_scene_lighting(arena, plan);
            Ok(grafted)
        })?;
        self.set_selection([imported.root]);
        Ok(Imported {
            root: imported.root,
            parts: imported.parts,
        })
    }

    pub fn import_instances(
        &mut self,
        bytes: &[u8],
        selection: Option<InstanceId>,
        name: &str,
    ) -> Result<ImportedInstances> {
        let source = load_astx(bytes).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    P,
                    "assets.errors.unable_read_name_error",
                    name = name.to_string(),
                    error = error.to_string()
                )
            )
        })?;
        let plan = plan_instances::<P>(
            self.arena(),
            self.root(),
            &source,
            selection,
            self.scene_root(),
        )?;
        if plan.is_empty() {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "assets.messages.no_instances_import_name",
                    name = name.to_string()
                )
            ));
        }
        let instances: usize = plan
            .iter()
            .map(|(top, _)| 1 + source.descendants(*top).len())
            .sum();
        let mut destinations: Vec<String> = Vec::new();
        for (_, into) in &plan {
            let Some(node) = self.arena().get(*into) else {
                continue;
            };
            if !destinations.contains(&node.name) {
                destinations.push(node.name.clone());
            }
        }

        let label = format!("Import {name}");
        let roots = self.edit(label, move |arena| {
            let mut roots = Vec::with_capacity(plan.len());
            for (top, into) in plan {
                roots.push(arena.graft_subtree(&source, top, into).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "assets.errors.failed_import_file_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?);
            }
            Ok(roots)
        })?;
        self.set_selection(roots.iter().copied());
        Ok(ImportedInstances {
            roots,
            instances,
            destinations,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedInstances {
    pub roots: Vec<InstanceId>,
    pub instances: usize,
    pub destinations: Vec<String>,
}

fn plan_instances<P: Policy>(
    arena: &InstanceArena,
    root: InstanceId,
    source: &InstanceArena,
    selection: Option<InstanceId>,
    scene: Option<InstanceId>,
) -> Result<Vec<(InstanceId, InstanceId)>> {
    let mut fresh = DataModel::new(RuntimeContext::Studio).instances;
    let fresh_root = fresh
        .iter()
        .find(|node| node.parent.is_none())
        .map(|node| node.id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "assets.actions.new_place_no_root")))?;
    core_scripts::install(&mut fresh, fresh_root);
    let mut plan = Vec::new();
    for top in source.iter().filter(|node| node.parent.is_none()) {
        if top.class == ClassId::DataModel {
            merge::<P>(arena, root, &fresh, fresh_root, source, top.id, &mut plan)?;
            continue;
        }
        if let Some((into, twin)) = furniture(arena, root, &fresh, fresh_root, source, top.id) {
            merge::<P>(arena, into, &fresh, twin, source, top.id, &mut plan)?;
            continue;
        }
        let into = insert::destination_in_scene(arena, top.class, selection, scene)
            .ok_or_else(|| anyhow!("{}", insert::refusal::<P>(arena, top.class, selection)))?;
        plan.push((top.id, into));
    }
    Ok(plan)
}

fn merge<P: Policy>(
    arena: &InstanceArena,
    into: InstanceId,
    fresh: &InstanceArena,
    fresh_into: InstanceId,
    source: &InstanceArena,
    from: InstanceId,
    plan: &mut Vec<(InstanceId, InstanceId)>,
) -> Result<()> {
    for child in source.children(from) {
        if let Some((existing, twin)) = furniture(arena, into, fresh, fresh_into, source, child) {
            merge::<P>(arena, existing, fresh, twin, source, child, plan)?;
            continue;
        }
        if let Some(node) = source.get(child)
            && api::class_by_id(node.class).is_service()
            && !insert::allows(arena, node.class, into)
        {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "assets.errors.invalid_service_parent_class",
                    class = node.class.name()
                )
            ));
        }
        plan.push((child, into));
    }
    Ok(())
}

fn furniture(
    arena: &InstanceArena,
    into: InstanceId,
    fresh: &InstanceArena,
    fresh_into: InstanceId,
    source: &InstanceArena,
    child: InstanceId,
) -> Option<(InstanceId, InstanceId)> {
    let node = source.get(child)?;
    let name = (!api::class_by_id(node.class).is_service()).then_some(node.name.as_str());
    let twin = matching_child(fresh, fresh_into, node.class, name)?;
    let existing = matching_child(arena, into, node.class, name)?;
    Some((existing, twin))
}

fn matching_child(
    arena: &InstanceArena,
    parent: InstanceId,
    class: ClassId,
    name: Option<&str>,
) -> Option<InstanceId> {
    arena.children(parent).into_iter().find(|id| {
        arena
            .get(*id)
            .is_some_and(|node| node.class == class && name.is_none_or(|name| node.name == name))
    })
}

#[cfg(test)]
mod tests;
