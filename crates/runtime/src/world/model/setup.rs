use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

use glam::Vec3;

use crate::datamodel::{DataModel, DataModelLoadError, RuntimeContext};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::physics::{AssemblyPartSet, MovingAssemblyStage, PhysicsBindings, new_physics_world};
use crate::world::QueryIndex;
use crate::world::collision_groups::CollisionGroups;
use crate::world::environment::{DEFAULT_GRAVITY, Lighting};
use crate::world::model::World;
use crate::world::model::colliders::ColliderCache;
use crate::world::model::water::WaterCache;
use crate::world::remote_motion::RemoteTimeline;

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> Self {
        Self::new_with_context(RuntimeContext::Server)
    }

    pub fn unix_time(&self) -> f64 {
        self.clock.unix_time()
    }

    pub fn fresh_seed(&self) -> u64 {
        self.entropy.seed()
    }

    pub fn next_random(&mut self) -> u64 {
        let state = self.rng.get_or_insert_with(|| self.entropy.seed());
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn use_time_and_entropy(
        &mut self,
        clock: std::sync::Arc<dyn crate::providers::Clock>,
        entropy: std::sync::Arc<dyn crate::providers::Entropy>,
    ) {
        self.clock = clock;
        self.entropy = entropy;
        self.rng = None;
    }

    pub fn game_identity(&self) -> &crate::session::GameIdentity {
        &self.game_identity
    }

    pub fn set_game_identity(&mut self, identity: crate::session::GameIdentity) {
        self.game_identity = identity;
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    pub fn set_server_id(&mut self, server_id: impl Into<String>) {
        self.server_id = server_id.into();
    }

    pub fn scene_id(&self) -> crate::world_api::SceneId {
        self.scene
    }

    pub fn new_with_context(context: RuntimeContext) -> Self {
        let data_model = DataModel::new(context);
        let world_root_id = data_model.get_service(ClassId::World).unwrap();
        Self::around(data_model, world_root_id)
    }

    fn around(data_model: DataModel, world_root_id: InstanceId) -> Self {
        Self {
            clock: std::sync::Arc::new(crate::providers::SystemClock),
            entropy: std::sync::Arc::new(crate::providers::OsEntropy),
            rng: None,
            gravity: DEFAULT_GRAVITY,
            gravity_direction: Vec3::NEG_Y,
            lighting: Lighting::default(),
            graphics: Default::default(),
            http_enabled: false,
            require_aliases: HashMap::new(),
            network: Default::default(),
            network_events: Default::default(),
            stats: Default::default(),
            timed_destroys: Default::default(),
            destruction: Default::default(),
            locale: "en-us".to_owned(),
            material_library: Default::default(),
            gui_input: Default::default(),
            instance_signals: Default::default(),
            bubbles: Default::default(),
            player_notices: Default::default(),
            data_model,
            scene: crate::world_api::SceneId::fresh(),
            native: None,
            control_intent: Default::default(),
            local_player: None,
            default_controls_enabled: true,
            input: Default::default(),
            mice: Default::default(),
            vr: Default::default(),
            animations: Default::default(),
            tracked_poses: Default::default(),
            world_root_id,
            physics: new_physics_world(),
            water_entries: Vec::new(),
            remote_impulses: Vec::new(),
            remote_motion: HashMap::new(),
            remote_timeline: RemoteTimeline::new(),
            assemblies: Vec::new(),
            assembly_fingerprint: 0,
            physical_links: Vec::new(),
            assembly_parts: AssemblyPartSet::default(),
            physics_scene: Default::default(),
            physics_bindings: PhysicsBindings::default(),
            water_ids: RwLock::new(WaterCache::default()),
            primitive_colliders: RwLock::new(ColliderCache::default()),
            ground: RwLock::new(None),
            waters: Default::default(),
            ground_age: 0.0,
            query_index: RwLock::new(QueryIndex::default()),
            moving_assembly_stage: MovingAssemblyStage::default(),
            collision_groups: CollisionGroups::default(),
            groups_stamp: 0,
            groups_revision: 0,
            last_step_millis: 0.0,
            movement_collider_index: None,
            predicted_movements: Default::default(),
            movement_trace: Default::default(),
            camera_brain: Default::default(),
            controller_steps: Vec::new(),
            controller_events: Default::default(),
            explosion_hits: Default::default(),
            warned_unbodied_movements: HashSet::new(),
            unbodied_for: HashMap::new(),
            controlled: None,
            controller_parts: HashMap::new(),
            instance_mirror: Default::default(),
            prompt_requests: Vec::new(),
            prompts: Default::default(),
            runtime_bakes: HashMap::new(),
            entities: crate::entities::Entities::new(),
            last_scene: None,
            step_scratch: Default::default(),
            join_payloads: HashMap::new(),
            core_actions: Vec::new(),
            session_switch: None,
            session_switching: (false, false),
            session: Default::default(),
            core_settings: Vec::new(),
            client_settings: serde_json::Value::Null,
            package_permissions: Default::default(),
            features: Default::default(),
            menu: Default::default(),
            input_bindings: {
                let mut bindings = crate::input_actions::InputBindings::default();
                bindings.set_assets(crate::input_actions::InputAssets::engine());
                bindings
            },
            input_frame: 0,
            input_actions_settled: None,
            local_seats: Vec::new(),
            networked: false,
            serving: false,
            simulation_settings: Default::default(),
            control_seen: Default::default(),
            data_stores: Default::default(),
            http: Default::default(),
            system: Default::default(),
            sockets: Default::default(),
            platform: Default::default(),
            window: Default::default(),
            remotes: Default::default(),
            tweens: Default::default(),
            paths: Default::default(),
            terrain_jobs: Default::default(),
            content: Default::default(),
            chat: Default::default(),
            notices: Default::default(),
            video_events: Default::default(),
            instance_events: Default::default(),
            ui_toggles: Default::default(),
            places: Default::default(),
            scenes: Default::default(),
            shader_reports: Default::default(),
            interactions: Default::default(),
            triggers: Default::default(),
            chat_outbox: Vec::new(),
            sound_events: Default::default(),
            gui_service_events: Default::default(),
            ui_commands: Vec::new(),
            announcements: Default::default(),
            focus_first: None,
            game_identity: Default::default(),
            server_id: String::new(),
            emotes: Default::default(),
            lighting_synced: Some(crate::instance::LightingRecord::default()),
            environment_blend: RwLock::new(Default::default()),
            project_settings: Default::default(),
            settings_layers: Default::default(),
            settings_seen: u64::MAX,
            always_relevant: HashSet::new(),
            replication_rules: Default::default(),
            current_camera: None,
            first_camera: [
                std::sync::atomic::AtomicU64::new(u64::MAX),
                std::sync::atomic::AtomicU64::new(0),
            ],
            fixed_clock: Default::default(),
            predicted_draw: None,
            walked_draws: HashMap::new(),
            silent_players: Vec::new(),
            silent_players_changed: false,
        }
    }

    pub fn from_instance_arena(
        context: RuntimeContext,
        instances: InstanceArena,
    ) -> Result<Self, DataModelLoadError> {
        let data_model = DataModel::from_instances(context, instances)?;
        let world_root_id = data_model
            .get_service(ClassId::World)
            .ok_or(DataModelLoadError::MissingService(ClassId::World))?;
        let mut world = Self::around(data_model, world_root_id);
        world.apply_environment_records();
        settle_world_membership(world.instances_mut(), world_root_id);
        curve_old_dolly_rails(world.instances_mut());
        world.sync_collision_groups();
        Ok(world)
    }
}

fn curve_old_dolly_rails(instances: &mut InstanceArena) {
    use crate::instance::object::{BuiltinComponent, ComponentKind, Curve};
    let paths: std::collections::BTreeSet<InstanceId> = instances
        .builtin_ids(ComponentKind::Dolly)
        .iter()
        .filter_map(|&rig| instances.object(rig)?.dolly()?.path)
        .collect();
    for path in paths {
        let Some(object) = instances.object(path) else {
            continue;
        };
        if object.curve().is_some() {
            continue;
        }
        let Some(frame) = instances.world_pose(path) else {
            continue;
        };
        let to_rail = frame.rotation.inverse();
        let points: Vec<Vec3> = instances
            .child_ids(path)
            .iter()
            .filter(|&&id| instances.object(id).is_some())
            .filter_map(|&id| instances.world_pose(id))
            .map(|pose| to_rail * (pose.position - frame.position))
            .collect();
        if points.len() >= 2 {
            let _ = instances.add_builtin(path, BuiltinComponent::Curve(Curve::through(points)));
        }
    }
}

pub fn settle_world_membership(instances: &mut InstanceArena, world_root: InstanceId) {
    use rayon::prelude::*;
    let nodes: Vec<&crate::instance::InstanceNode> = instances.iter().collect();
    let arena = &*instances;
    let membership: Vec<_> = nodes
        .par_iter()
        .with_min_len(1024)
        .filter_map(|node| match &node.component {
            InstanceComponent::Object(object) => {
                let in_world = arena.is_descendant_of(node.id, world_root);
                (object.in_world != in_world).then_some((node.id, in_world))
            }
            _ => None,
        })
        .collect();
    drop(nodes);
    for (id, in_world) in membership {
        if let Some(node) = instances.get_mut(id)
            && let InstanceComponent::Object(object) = &mut node.component
        {
            object.in_world = in_world;
        }
    }
}
