use serde::{Deserialize, Serialize};

use crate::animation::player::{CapturedGraph, GraphId, Track, TrackId};
use crate::datamodel::RuntimeContext;
use crate::instance::{InstanceId, PlayerComponent};
use crate::native::{App, CoreScript, Install, ResourceFate, Role};
use crate::world::{ControlIntent, World};
use crate::world_api::SceneId;

const CORE_OVERLAY_NAME: &str = "CoreOverlay";

pub const SNAPSHOT_FORMAT: u32 = 5;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub format: u32,
    scene: SceneId,
    context: RuntimeContext,
    instances: Vec<u8>,
    ids: Vec<InstanceId>,
    resources: Vec<(String, serde_json::Value)>,
    tracks: Vec<(TrackId, Track)>,
    active_tracks: Vec<TrackId>,
    next_track: u64,
    graphs: Vec<(GraphId, CapturedGraph)>,
    active_graphs: Vec<GraphId>,
    control: ControlIntent,
    default_controls_enabled: bool,
    local_player: Option<i64>,
    players: Vec<(i64, InstanceId, PlayerComponent)>,
    joined: Vec<i64>,
    #[serde(default)]
    hovers: Vec<(i64, InstanceId)>,
    in_triggers: Vec<(InstanceId, InstanceId)>,
    prompts: crate::world::PromptsSnapshot,
    entities: crate::entities::EntitiesSnapshot,
    #[serde(default)]
    answered_remotes: Vec<InstanceId>,
    #[serde(default)]
    remote_types: Vec<(InstanceId, Vec<String>)>,
}

impl WorldSnapshot {
    pub fn to_bytes(&self) -> Result<Vec<u8>, RestoreError> {
        serde_json::to_vec(self).map_err(|error| RestoreError::Encode(error.to_string()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RestoreError> {
        let snapshot: Self = serde_json::from_slice(bytes)
            .map_err(|error| RestoreError::Decode(error.to_string()))?;
        if snapshot.format != SNAPSHOT_FORMAT {
            return Err(RestoreError::Format(snapshot.format));
        }
        Ok(snapshot)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    Encode(String),
    Decode(String),
    Format(u32),
    Instances(String),
    Install(String),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Encode(error) => write!(f, "the world could not be captured: {error}"),
            Self::Decode(error) => write!(f, "the snapshot could not be read: {error}"),
            Self::Format(format) => write!(
                f,
                "the snapshot is format {format}; this build reads {SNAPSHOT_FORMAT}"
            ),
            Self::Instances(error) => write!(f, "the instances did not load back: {error}"),
            Self::Install(error) => write!(f, "the game's install failed: {error}"),
        }
    }
}

impl std::error::Error for RestoreError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub restored: Vec<String>,
    pub resets: Vec<(String, String)>,
    pub incompatible: Vec<(String, String)>,
}

impl RestoreReport {
    pub fn lines(&self) -> Vec<String> {
        let resets = self
            .resets
            .iter()
            .map(|(what, why)| format!("reset {what}: {why}"));
        let incompatible = self
            .incompatible
            .iter()
            .map(|(what, why)| format!("could not restore {what}: {why}"));
        resets.chain(incompatible).collect()
    }
}

impl World {
    pub fn restored_players(&self) -> Vec<i64> {
        let mut players: Vec<i64> = self
            .data_model
            .player_instances()
            .map(|(player, _)| player)
            .collect();
        players.sort_unstable();
        players
    }

    pub(crate) fn capture_tree(&self) -> Result<(Vec<InstanceId>, Vec<u8>), RestoreError> {
        capture_arena(self.instances(), &self.engine_interface())
    }

    pub(crate) fn engine_interface(&self) -> Vec<InstanceId> {
        self.data_model
            .get_service(crate::instance::ClassId::EngineUI)
            .map(|core| {
                self.instances()
                    .child_ids(core)
                    .iter()
                    .copied()
                    .filter(|child| {
                        self.node(*child)
                            .is_none_or(|node| node.name != CORE_OVERLAY_NAME)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn capture(&self) -> Result<WorldSnapshot, RestoreError> {
        let (ids, instances) = self.capture_tree()?;
        let (tracks, active_tracks, next_track) = self.capture_tracks();
        let (graphs, active_graphs) = self.capture_graphs();
        let (answered_remotes, remote_types) = self.capture_remotes();
        Ok(WorldSnapshot {
            format: SNAPSHOT_FORMAT,
            scene: self.scene_id(),
            context: self.data_model.context(),
            instances,
            ids,
            resources: self
                .native()
                .map(|native| native.resources().capture())
                .unwrap_or_default(),
            tracks,
            active_tracks,
            next_track,
            graphs,
            active_graphs,
            control: self.control_intent(),
            default_controls_enabled: self.default_controls_enabled(),
            local_player: self.local_player,
            players: self
                .data_model
                .player_instances()
                .filter_map(|(player, instance)| {
                    let component = self.data_model.player_component(player)?;
                    Some((player, instance, component.clone()))
                })
                .collect(),
            joined: self.joined_players(),
            hovers: self.click_hovers(),
            in_triggers: self.trigger_contents(),
            prompts: self.capture_prompts(),
            entities: self.entities.capture(),
            answered_remotes,
            remote_types,
        })
    }

    pub fn restore_scripted(
        snapshot: WorldSnapshot,
        place: &crate::instance::InstanceArena,
    ) -> Result<(World, usize), RestoreError> {
        let arena = crate::serialize::load_astx_numbered(&snapshot.instances, &snapshot.ids)
            .map_err(|error| RestoreError::Instances(error.to_string()))?;
        let mut world = World::from_instance_arena(snapshot.context, arena)
            .map_err(|error| RestoreError::Instances(error.to_string()))?;
        world.scene = snapshot.scene;
        for (player, instance, component) in &snapshot.players {
            world
                .data_model
                .restore_player(*player, *instance, component.clone());
        }
        world.restore_joined(&[]);
        world.local_player = snapshot.local_player;
        world.set_default_controls_enabled(snapshot.default_controls_enabled);
        world.control_intent = snapshot.control;
        world.restore_tracks(snapshot.tracks, snapshot.active_tracks, snapshot.next_track);
        world.restore_graphs(snapshot.graphs, snapshot.active_graphs);
        let _ = world.entities.restore(&snapshot.entities);
        let named: std::collections::HashMap<(String, crate::instance::ClassId), InstanceId> =
            world
                .instances()
                .iter()
                .filter(|node| {
                    matches!(
                        node.component,
                        crate::instance::InstanceComponent::Script(_)
                    )
                })
                .filter_map(|node| {
                    Some(((world.instances().full_name(node.id)?, node.class), node.id))
                })
                .collect();
        let mut updated = 0;
        for node in place.iter() {
            let crate::instance::InstanceComponent::Script(script) = &node.component else {
                continue;
            };
            let here = place
                .unique_id(node.id)
                .and_then(|unique| world.instances().find_by_unique_id(unique))
                .or_else(|| {
                    let name = place.full_name(node.id)?;
                    named.get(&(name, node.class)).copied()
                });
            let Some(here) = here else {
                continue;
            };
            if let Some(crate::instance::InstanceComponent::Script(current)) =
                world.node_mut(here).map(|node| &mut node.component)
                && (current.source != script.source || current.disabled != script.disabled)
            {
                current.source.clone_from(&script.source);
                current.disabled = script.disabled;
                updated += 1;
            }
        }
        Ok((world, updated))
    }

    pub fn restore(
        snapshot: WorldSnapshot,
        role: Role,
        core_scripts: &[CoreScript],
        install: Install,
    ) -> Result<(World, RestoreReport), RestoreError> {
        Self::restore_with(snapshot, role, |_| core_scripts.to_vec(), install)
    }

    pub fn restore_with(
        snapshot: WorldSnapshot,
        role: Role,
        core_scripts: impl FnOnce(&World) -> Vec<CoreScript>,
        install: Install,
    ) -> Result<(World, RestoreReport), RestoreError> {
        let arena = crate::serialize::load_astx_numbered(&snapshot.instances, &snapshot.ids)
            .map_err(|error| RestoreError::Instances(error.to_string()))?;
        let mut world = World::from_instance_arena(snapshot.context, arena)
            .map_err(|error| RestoreError::Instances(error.to_string()))?;
        world.scene = snapshot.scene;
        for (player, instance, component) in &snapshot.players {
            world
                .data_model
                .restore_player(*player, *instance, component.clone());
        }
        world.restore_joined(&snapshot.joined);
        world.restore_click_hovers(&snapshot.hovers);
        world.restore_trigger_contents(&snapshot.in_triggers);
        world.restore_prompts(snapshot.prompts);
        world.local_player = snapshot.local_player;
        world.set_default_controls_enabled(snapshot.default_controls_enabled);
        world.control_intent = snapshot.control;
        world.restore_tracks(snapshot.tracks, snapshot.active_tracks, snapshot.next_track);
        world.restore_graphs(snapshot.graphs, snapshot.active_graphs);
        let refused_types = world.restore_remotes(snapshot.answered_remotes, snapshot.remote_types);

        let mut app = App::new(role);
        app.add_core_scripts(&core_scripts(&world));
        install(&mut app).map_err(|error| RestoreError::Install(error.to_string()))?;
        let mut runtime = app
            .finish()
            .map_err(|error| RestoreError::Install(error.to_string()))?;
        let mut report = RestoreReport::default();
        for (remote, reason) in refused_types {
            report
                .incompatible
                .push((format!("remote {remote} argument types"), reason));
        }
        for fate in runtime.resources_mut().restore(snapshot.resources) {
            match fate {
                ResourceFate::Restored(id) => report.restored.push(id),
                ResourceFate::Reset { resource, reason } => report.resets.push((resource, reason)),
                ResourceFate::Incompatible { resource, reason } => {
                    report.incompatible.push((resource, reason));
                }
            }
        }
        world.install_native(runtime);
        match world.entities.restore(&snapshot.entities) {
            Ok((count, migration, boxes)) => {
                report.restored.push(format!("{count} entities"));
                for handle in boxes {
                    report.resets.push((
                        format!("entity mesh {handle}"),
                        "imported geometry is not kept: drawn as a box until its maker interns it again"
                            .to_owned(),
                    ));
                }
                for (what, why) in migration.reset {
                    report.resets.push((format!("entity field {what}"), why));
                }
                for (what, why) in migration.dropped {
                    report
                        .incompatible
                        .push((format!("entity data {what}"), why));
                }
            }
            Err(reason) => report.incompatible.push(("entities".to_owned(), reason)),
        }
        report.resets.push((
            "graph players".to_owned(),
            "animation graphs start again".to_owned(),
        ));
        Ok((world, report))
    }
}

pub(crate) fn capture_arena(
    arena: &crate::instance::InstanceArena,
    excluded: &[InstanceId],
) -> Result<(Vec<InstanceId>, Vec<u8>), RestoreError> {
    let mut skipped: std::collections::HashSet<InstanceId> = excluded.iter().copied().collect();
    for root in excluded {
        skipped.extend(arena.descendants(*root));
    }
    let ids: Vec<InstanceId> = crate::serialize::instance_ids(arena)
        .into_iter()
        .filter(|id| !skipped.contains(id))
        .collect();
    let instances = crate::serialize::save_astx_excluding(arena, excluded)
        .map_err(|error| RestoreError::Encode(error.to_string()))?;
    Ok((ids, instances))
}

#[cfg(test)]
mod tests;
