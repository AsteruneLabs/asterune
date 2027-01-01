use std::sync::Arc;

use asterune_game_core::animation::{GraphDef, RetargetProfileDef};
use asterune_game_core::instance::{
    ClassId, InstanceComponent, InstanceId, RigControlComponent, RigControlKind,
};

use super::*;
use crate::text::{Policy, tr};

impl<P: Policy> Document<P> {
    pub fn graph(&self, id: InstanceId) -> Option<Arc<GraphDef>> {
        match &self.arena().get(id)?.component {
            InstanceComponent::AnimationGraph(graph) => Some(Arc::clone(&graph.graph)),
            _ => None,
        }
    }

    pub fn create_graph(
        &mut self,
        parent: Option<InstanceId>,
        name: &str,
        graph: GraphDef,
    ) -> Result<InstanceId> {
        let parent = parent
            .filter(|id| self.arena().get(*id).is_some())
            .or_else(|| {
                self.arena()
                    .iter()
                    .find(|node| node.class == ClassId::World)
                    .map(|node| node.id)
            });
        let name = if name.trim().is_empty() {
            "AnimationGraph"
        } else {
            name.trim()
        }
        .to_owned();
        let id = self.batched("New Animation Graph", |document| -> Result<InstanceId> {
            let id = document.insert_instance(ClassId::AnimationGraph, parent)?;
            document.edit("New Animation Graph", move |arena| {
                arena.set_name(id, name).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animgraph.errors.failed_name_graph_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                let node = arena.get_mut(id).ok_or_else(|| {
                    anyhow!("{}", tr!(P, "animgraph.actions.new_graph_no_longer_exists"))
                })?;
                if let InstanceComponent::AnimationGraph(component) = &mut node.component {
                    component.graph = Arc::new(graph);
                }
                arena.notify_changed(id, "GraphData");
                Ok(())
            })?;
            Ok(id)
        })?;
        self.set_selection([id]);
        Ok(id)
    }

    pub fn set_graph(
        &mut self,
        id: InstanceId,
        graph: GraphDef,
        label: &str,
        coalesce: bool,
    ) -> Result<()> {
        let mutate = move |arena: &mut InstanceArena| -> Result<()> {
            let node = arena
                .get_mut(id)
                .ok_or_else(|| anyhow!("{}", tr!(P, "animgraph.labels.graph_no_longer_exists")))?;
            let InstanceComponent::AnimationGraph(component) = &mut node.component else {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animgraph.errors.name_not_animation_graph",
                        name = node.name
                    )
                ));
            };
            if *component.graph == graph {
                return Ok(());
            }
            component.graph = Arc::new(graph);
            arena.notify_changed(id, "GraphData");
            Ok(())
        };
        if coalesce {
            self.edit_coalesced_for(id, label, mutate)
        } else {
            self.edit(label, mutate)
        }
    }

    pub fn retarget_profile(&self, id: InstanceId) -> Option<Arc<RetargetProfileDef>> {
        match &self.arena().get(id)?.component {
            InstanceComponent::RetargetProfile(profile) => Some(Arc::clone(&profile.profile)),
            _ => None,
        }
    }

    pub fn create_retarget_profile(
        &mut self,
        rig: InstanceId,
        name: &str,
        profile: RetargetProfileDef,
    ) -> Result<InstanceId> {
        if self.arena().get(rig).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "animgraph.labels.rig_no_longer_exists")
            ));
        }
        let name = if name.trim().is_empty() {
            "RetargetProfile"
        } else {
            name.trim()
        }
        .to_owned();
        self.batched("New Retarget Profile", |document| -> Result<InstanceId> {
            let id = document.insert_instance(ClassId::RetargetProfile, Some(rig))?;
            document.edit("New Retarget Profile", move |arena| {
                arena.set_name(id, name).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animgraph.errors.failed_name_profile_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                if let Some(node) = arena.get_mut(id)
                    && let InstanceComponent::RetargetProfile(component) = &mut node.component
                {
                    component.profile = Arc::new(profile);
                }
                arena.notify_changed(id, "ProfileData");
                Ok(())
            })?;
            Ok(id)
        })
    }

    pub fn set_retarget_profile(
        &mut self,
        id: InstanceId,
        profile: RetargetProfileDef,
        label: &str,
    ) -> Result<()> {
        self.edit(label, move |arena| {
            let node = arena
                .get_mut(id)
                .ok_or_else(|| anyhow!("{}", tr!(P, "common.labels.profile_no_longer_exists")))?;
            let InstanceComponent::RetargetProfile(component) = &mut node.component else {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animgraph.errors.name_not_retarget_profile",
                        name = node.name
                    )
                ));
            };
            if *component.profile == profile {
                return Ok(());
            }
            component.profile = Arc::new(profile);
            arena.notify_changed(id, "ProfileData");
            Ok(())
        })
    }

    pub fn add_rig_control(
        &mut self,
        rig: InstanceId,
        name: &str,
        control: RigControlComponent,
    ) -> Result<InstanceId> {
        if self.arena().get(rig).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "animgraph.labels.rig_no_longer_exists")
            ));
        }
        let class = match control.kind {
            RigControlKind::Ik => ClassId::IKControl,
            RigControlKind::LookAt => ClassId::LookAtControl,
            RigControlKind::FootPlacement => ClassId::FootPlacementControl,
            RigControlKind::Spring => ClassId::SpringControl,
        };
        let label = format!("Add {}", class.name());
        let name = if name.trim().is_empty() {
            class.name()
        } else {
            name.trim()
        }
        .to_owned();
        let id = self.batched(label.clone(), |document| -> Result<InstanceId> {
            let id = document.insert_instance(class, Some(rig))?;
            document.edit(label.clone(), move |arena| {
                arena.set_name(id, name).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animgraph.errors.failed_name_control_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                if let Some(node) = arena.get_mut(id)
                    && let InstanceComponent::RigControl(component) = &mut node.component
                {
                    *component = control.sanitized();
                }
                Ok(())
            })?;
            Ok(id)
        })?;
        self.set_selection([id]);
        Ok(id)
    }

    pub fn set_rig_control(
        &mut self,
        id: InstanceId,
        label: &str,
        coalesce: bool,
        change: impl FnOnce(&mut RigControlComponent) + 'static,
    ) -> Result<()> {
        let mutate = move |arena: &mut InstanceArena| -> Result<()> {
            let node = arena.get_mut(id).ok_or_else(|| {
                anyhow!("{}", tr!(P, "animgraph.labels.control_no_longer_exists"))
            })?;
            let InstanceComponent::RigControl(component) = &mut node.component else {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "animgraph.errors.name_not_rig_control", name = node.name)
                ));
            };
            change(component);
            *component = component.clone().sanitized();
            Ok(())
        };
        if coalesce {
            self.edit_coalesced_for(id, label, mutate)
        } else {
            self.edit(label, mutate)
        }
    }
}
