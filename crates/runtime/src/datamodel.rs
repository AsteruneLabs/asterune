use std::collections::BTreeMap;

use crate::api::ExecutionContext;
use crate::instance::{
    AnimationsComponent, AudioComponent, CameraComponent, ChatComponent, ClassId, InstanceArena,
    InstanceComponent, InstanceId, NetworkSettingsComponent, PhysicsSettingsComponent,
    PlayerComponent, PlayersServiceComponent, PromptsComponent, SelectionServiceComponent,
    StatsItemComponent, UiComponent, WorldRecord,
};
use crate::reflection::ReflectionRegistry;
use crate::{api, gui};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RuntimeContext {
    Server,
    Client,
    Studio,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimulationState {
    Editing,
    Running,
}

impl RuntimeContext {
    pub fn from_env() -> Self {
        match asterune_env::CONTEXT.string().as_deref() {
            Some("studio") => Self::Studio,
            Some("client") => Self::Client,
            _ => Self::Server,
        }
    }

    pub const fn initial_simulation(self) -> SimulationState {
        match self {
            Self::Studio => SimulationState::Editing,
            Self::Server | Self::Client => SimulationState::Running,
        }
    }

    pub const fn execution(self) -> ExecutionContext {
        match self {
            Self::Server => ExecutionContext::GameServer,
            Self::Client => ExecutionContext::GameClient,
            Self::Studio => ExecutionContext::Studio,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataModelLoadError {
    MissingRoot,
    MultipleRoots,
    MissingService(ClassId),
    DuplicateService(ClassId),
}

impl std::fmt::Display for DataModelLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingRoot => f.write_str("instance arena has no DataModel root"),
            Self::MultipleRoots => f.write_str("instance arena has multiple DataModel roots"),
            Self::MissingService(class) => {
                write!(f, "instance arena has no {} service", class.name())
            }
            Self::DuplicateService(class) => {
                write!(f, "instance arena has multiple {} services", class.name())
            }
        }
    }
}

impl std::error::Error for DataModelLoadError {}

pub struct DataModel {
    pub instances: InstanceArena,
    pub reflection: &'static ReflectionRegistry,
    pub root: InstanceId,
    services: BTreeMap<ClassId, InstanceId>,
    players: BTreeMap<i64, InstanceId>,
    context: RuntimeContext,
    simulation: SimulationState,
}

fn service_classes() -> impl Iterator<Item = ClassId> {
    api::classes()
        .filter(|spec| spec.is_service())
        .filter_map(|spec| spec.id())
        .filter(|class| missing_module(*class).is_none())
}

pub fn missing_module(class: ClassId) -> Option<&'static str> {
    match class {
        ClassId::Navigation if !crate::world::navigation::is_available() => Some("navigation"),
        ClassId::Audio if !crate::modules::has(crate::modules::LinkedModule::Audio) => {
            Some("audio")
        }
        ClassId::Animations if !crate::modules::has(crate::modules::LinkedModule::Animation) => {
            Some("animation")
        }
        _ => None,
    }
}

pub(crate) fn world_terrain(
    instances: &InstanceArena,
    world_root: InstanceId,
) -> Option<InstanceId> {
    instances
        .find_first_child_of_class(world_root, ClassId::Terrain, false)
        .or_else(|| {
            instances
                .children(world_root)
                .into_iter()
                .find_map(|scene| {
                    instances.find_first_child_of_class(scene, ClassId::Terrain, false)
                })
        })
}

impl DataModel {
    pub fn new(context: RuntimeContext) -> Self {
        let mut instances = InstanceArena::new();
        let root = instances.allocate(ClassId::DataModel, "game", InstanceComponent::None);
        let mut services = BTreeMap::new();
        for class in service_classes().filter(|class| visible(*class, context)) {
            let component = default_service_component(class);
            let id = instances.allocate(class, class.name(), component);
            instances.set_parent(id, Some(root)).unwrap();
            services.insert(class, id);
        }
        if let Some(world_root) = services.get(&ClassId::World).copied() {
            let camera = instances.allocate(
                ClassId::Camera,
                "Camera",
                InstanceComponent::Camera(CameraComponent::default()),
            );
            let _ = instances.set_parent(camera, Some(world_root));
            if asterune_core_types::terrain::algorithms().is_some() {
                let terrain = instances.allocate(
                    ClassId::Terrain,
                    "Terrain",
                    InstanceComponent::Terrain(Box::default()),
                );
                let _ = instances.set_parent(terrain, Some(world_root));
            }
        }
        if let Some(stats) = services.get(&ClassId::Stats).copied() {
            use crate::instance::StatsMetric;

            let mut group = |name: &str, metrics: &[(&str, StatsMetric)]| {
                let root = instances.allocate(
                    ClassId::StatsItem,
                    name,
                    InstanceComponent::StatsItem(Default::default()),
                );
                let _ = instances.set_parent(root, Some(stats));
                for (child_name, metric) in metrics {
                    let child = instances.allocate(
                        ClassId::StatsItem,
                        *child_name,
                        InstanceComponent::StatsItem(StatsItemComponent {
                            metric: *metric,
                            ..Default::default()
                        }),
                    );
                    let _ = instances.set_parent(child, Some(root));
                }
            };
            group(
                "World",
                &[
                    ("Instances", StatsMetric::InstanceCount),
                    ("Objects", StatsMetric::PartCount),
                    ("Players", StatsMetric::PlayerCount),
                ],
            );
            group(
                "Physics",
                &[
                    ("Sleeping Bodies", StatsMetric::SleepingPartCount),
                    ("Awake Bodies", StatsMetric::AwakePartCount),
                    ("Constraints", StatsMetric::ConstraintCount),
                    ("Step Time", StatsMetric::PhysicsStepTimeMs),
                ],
            );
            group(
                "Frame",
                &[
                    ("Step Time", StatsMetric::StepTimeMs),
                    ("Script Time", StatsMetric::ScriptStepTimeMs),
                    ("FPS", StatsMetric::FramesPerSecond),
                ],
            );
            group(
                "Scripts",
                &[
                    ("Active Scripts", StatsMetric::ActiveScriptCount),
                    ("Lua Heap", StatsMetric::LuaHeapBytes),
                    ("Animation Tracks", StatsMetric::ActiveAnimationCount),
                    ("Tweens", StatsMetric::ActiveTweenCount),
                ],
            );
            group(
                "Parallel",
                &[
                    ("Groups", StatsMetric::ParallelGroupCount),
                    ("Items", StatsMetric::ParallelItemCount),
                ],
            );
            group(
                "Network",
                &[("Pending Requests", StatsMetric::PendingRequestCount)],
            );
            group(
                "Collections",
                &[("Tagged Instances", StatsMetric::TaggedInstanceCount)],
            );
            group(
                "Memory",
                &[
                    ("Lua Heap", StatsMetric::LuaHeapBytes),
                    ("Process Resident", StatsMetric::ProcessResidentBytes),
                ],
            );
        }
        instances.drain_events();
        Self {
            instances,
            reflection: ReflectionRegistry::standard(),
            root,
            services,
            players: BTreeMap::new(),
            context,
            simulation: context.initial_simulation(),
        }
    }

    pub fn from_instances(
        context: RuntimeContext,
        mut instances: InstanceArena,
    ) -> Result<Self, DataModelLoadError> {
        let roots: Vec<_> = instances
            .iter()
            .filter(|node| node.class == ClassId::DataModel && node.parent.is_none())
            .map(|node| node.id)
            .collect();
        let root = match roots.as_slice() {
            [] => return Err(DataModelLoadError::MissingRoot),
            [root] => *root,
            _ => return Err(DataModelLoadError::MultipleRoots),
        };

        let service_nodes: Vec<_> = instances
            .children(root)
            .into_iter()
            .filter_map(|id| {
                let node = instances.get(id)?;
                api::class_by_id(node.class)
                    .is_service()
                    .then_some((node.class, node.id))
            })
            .collect();
        let mut services = BTreeMap::new();
        for (class, id) in service_nodes {
            if !visible(class, context) || missing_module(class).is_some() {
                let _ = instances.destroy(id);
                continue;
            }
            if services.insert(class, id).is_some() {
                return Err(DataModelLoadError::DuplicateService(class));
            }
            if instances
                .get(id)
                .is_some_and(|node| matches!(node.component, InstanceComponent::None))
                && let component = default_service_component(class)
                && !matches!(component, InstanceComponent::None)
                && let Some(node) = instances.get_mut(id)
            {
                node.component = component;
                instances.note_component_replaced(id);
            }
        }
        for class in service_classes().filter(|class| visible(*class, context)) {
            if services.contains_key(&class) {
                continue;
            }
            let id = instances.allocate(class, class.name(), default_service_component(class));
            let _ = instances.set_parent(id, Some(root));
            services.insert(class, id);
        }
        if let Some(world_root) = services.get(&ClassId::World).copied() {
            if instances
                .find_first_child_of_class(world_root, ClassId::Camera, false)
                .is_none()
            {
                let camera = instances.allocate(
                    ClassId::Camera,
                    "Camera",
                    InstanceComponent::Camera(CameraComponent::default()),
                );
                let _ = instances.set_parent(camera, Some(world_root));
            }
            if asterune_core_types::terrain::algorithms().is_some()
                && world_terrain(&instances, world_root).is_none()
            {
                let terrain = instances.allocate(
                    ClassId::Terrain,
                    "Terrain",
                    InstanceComponent::Terrain(Box::default()),
                );
                let _ = instances.set_parent(terrain, Some(world_root));
            }
        }
        instances.drain_events();
        Ok(Self {
            instances,
            reflection: ReflectionRegistry::standard(),
            root,
            services,
            players: BTreeMap::new(),
            context,
            simulation: context.initial_simulation(),
        })
    }
    pub fn simulation(&self) -> SimulationState {
        self.simulation
    }

    pub fn set_simulation(&mut self, simulation: SimulationState) {
        self.simulation = simulation;
    }

    pub fn context(&self) -> RuntimeContext {
        self.context
    }
    pub fn get_service(&self, class: ClassId) -> Option<InstanceId> {
        self.services.get(&class).copied()
    }

    pub fn world_record(&self) -> WorldRecord {
        self.get_service(ClassId::World)
            .and_then(|id| self.instances.get(id))
            .and_then(|node| match &node.component {
                InstanceComponent::WorldSettings(record) => Some(*record),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn network_settings(&self) -> NetworkSettingsComponent {
        self.get_service(ClassId::Network)
            .and_then(|id| self.instances.get(id))
            .and_then(|node| match &node.component {
                InstanceComponent::NetworkSettings(settings) => Some(*settings),
                _ => None,
            })
            .unwrap_or_default()
    }
    pub fn is_service(&self, id: InstanceId) -> bool {
        self.services.values().any(|service| *service == id)
    }
    pub fn find_service(&self, name: &str) -> Option<InstanceId> {
        self.services
            .iter()
            .find_map(|(class, id)| (class.name() == name).then_some(*id))
    }

    pub fn player_instance(&self, player_id: i64) -> Option<InstanceId> {
        self.players.get(&player_id).copied()
    }

    pub fn player_instances(&self) -> impl Iterator<Item = (i64, InstanceId)> + '_ {
        self.players.iter().map(|(player, id)| (*player, *id))
    }

    pub fn player_component(&self, player_id: i64) -> Option<&PlayerComponent> {
        match &self
            .instances
            .get(self.player_instance(player_id)?)?
            .component
        {
            InstanceComponent::Player(component) => Some(component),
            _ => None,
        }
    }

    pub fn player_component_mut(&mut self, player_id: i64) -> Option<&mut PlayerComponent> {
        let id = self.player_instance(player_id)?;
        match &mut self.instances.get_mut(id)?.component {
            InstanceComponent::Player(component) => Some(component),
            _ => None,
        }
    }

    pub fn player_records(&self) -> Vec<(i64, String)> {
        self.players
            .iter()
            .filter_map(|(player_id, instance_id)| {
                self.instances
                    .get(*instance_id)
                    .map(|node| (*player_id, node.name.clone()))
            })
            .collect()
    }

    pub fn players_settings(&self) -> PlayersServiceComponent {
        let Some(players) = self.get_service(ClassId::Players) else {
            return PlayersServiceComponent::default();
        };
        self.instances
            .get(players)
            .and_then(|node| match &node.component {
                InstanceComponent::PlayersService(value) => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn set_max_players(&mut self, value: u32) {
        let Some(players) = self.get_service(ClassId::Players) else {
            return;
        };
        if let Some(node) = self.instances.get_mut(players)
            && let InstanceComponent::PlayersService(players) = &mut node.component
        {
            players.max_players = value.max(1);
        }
    }

    pub fn built_in_enabled(&self, built_in: u8) -> bool {
        let Some(gui_service) = self.get_service(ClassId::UI) else {
            return true;
        };
        let Some(InstanceComponent::UI(gui_service)) =
            self.instances.get(gui_service).map(|node| &node.component)
        else {
            return true;
        };
        gui_service
            .built_in_enabled
            .get(usize::from(built_in))
            .copied()
            .unwrap_or(true)
    }

    pub fn set_built_in_enabled(&mut self, built_in: u8, enabled: bool) {
        let Some(gui_service) = self.get_service(ClassId::UI) else {
            return;
        };
        let Some(node) = self.instances.get_mut(gui_service) else {
            return;
        };
        let InstanceComponent::UI(gui_service) = &mut node.component else {
            return;
        };
        if let Some(value) = gui_service.built_in_enabled.get_mut(usize::from(built_in)) {
            *value = enabled;
        }
    }

    pub fn restore_player(
        &mut self,
        player_id: i64,
        instance: InstanceId,
        component: PlayerComponent,
    ) {
        if let Some(node) = self.instances.get_mut(instance)
            && node.class == ClassId::Player
        {
            node.component = InstanceComponent::Player(component);
            self.players.insert(player_id, instance);
        }
    }

    pub fn on_player_join(&mut self, player_id: i64, username: &str) -> Option<InstanceId> {
        if let Some(existing) = self.player_instance(player_id) {
            return Some(existing);
        }
        let players = self.get_service(ClassId::Players)?;
        let player = self.instances.allocate(
            ClassId::Player,
            username,
            InstanceComponent::Player(PlayerComponent::new(username)),
        );
        self.instances.set_parent(player, Some(players)).ok()?;
        if gui::setup_player_ui(&mut self.instances, player).is_err() {
            let _ = self.instances.destroy(player);
            return None;
        }
        self.players.insert(player_id, player);
        Some(player)
    }

    pub fn on_character_spawn(&mut self, player_id: i64) -> bool {
        self.player_instance(player_id).is_some()
    }

    pub fn on_player_removing(&mut self, player_id: i64) -> bool {
        let Some(player) = self.players.remove(&player_id) else {
            return false;
        };
        self.instances.destroy(player).is_ok()
    }
}

fn visible(class: ClassId, context: RuntimeContext) -> bool {
    api::class_by_id(class)
        .contexts
        .contains(context.execution())
}

pub(crate) fn default_service_component(class: ClassId) -> InstanceComponent {
    match class {
        ClassId::Players => InstanceComponent::PlayersService(PlayersServiceComponent::default()),
        ClassId::Audio => InstanceComponent::Audio(AudioComponent::default()),
        ClassId::Selection => {
            InstanceComponent::SelectionService(SelectionServiceComponent::default())
        }
        ClassId::UI => InstanceComponent::UI(UiComponent::default()),
        ClassId::Chat => InstanceComponent::Chat(ChatComponent::default()),
        ClassId::Prompts => InstanceComponent::Prompts(PromptsComponent::default()),
        ClassId::Animations => InstanceComponent::Animations(AnimationsComponent::default()),
        ClassId::Physics => InstanceComponent::PhysicsSettings(PhysicsSettingsComponent::default()),
        ClassId::Network => InstanceComponent::NetworkSettings(NetworkSettingsComponent::default()),
        ClassId::World => InstanceComponent::WorldSettings(WorldRecord::default()),
        _ => InstanceComponent::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serialize::{load_astx, save_astx};

    #[test]
    fn loaded_service_outside_context_dropped() {
        let server = DataModel::new(RuntimeContext::Server);
        let mut arena = server.instances;
        let storage = arena
            .find_first_child_of_class(server.root, ClassId::Server, false)
            .expect("the server has a Server");
        let secret = arena.allocate(ClassId::Folder, "Secret", InstanceComponent::None);
        arena.set_parent(secret, Some(storage)).unwrap();
        let bytes = save_astx(&arena).unwrap();

        let client =
            DataModel::from_instances(RuntimeContext::Client, load_astx(&bytes).unwrap()).unwrap();
        assert!(client.get_service(ClassId::Server).is_none());
        assert!(client.find_service("Server").is_none());
        assert!(
            !client.instances.iter().any(|node| node.name == "Secret"),
            "what the service held is gone with it"
        );
        assert!(client.get_service(ClassId::Network).is_some());

        let bytes = save_astx(&DataModel::new(RuntimeContext::Client).instances).unwrap();
        let server =
            DataModel::from_instances(RuntimeContext::Server, load_astx(&bytes).unwrap()).unwrap();
        assert!(server.get_service(ClassId::Network).is_some());

        for context in [
            RuntimeContext::Server,
            RuntimeContext::Client,
            RuntimeContext::Studio,
        ] {
            let bytes = save_astx(&DataModel::new(RuntimeContext::Studio).instances).unwrap();
            let loaded = DataModel::from_instances(context, load_astx(&bytes).unwrap()).unwrap();
            for (class, id) in &loaded.services {
                assert!(
                    visible(*class, context),
                    "{} is indexed in {context:?}",
                    class.name()
                );
                assert!(
                    loaded.instances.get(*id).is_some(),
                    "{} is dead",
                    class.name()
                );
            }
            loaded.instances.check_invariants().unwrap();
        }
    }

    #[test]
    fn loaded_datamodel_rebuilds_service_indexes() {
        let original = DataModel::new(RuntimeContext::Studio);
        let arena = load_astx(&save_astx(&original.instances).unwrap()).unwrap();
        let loaded = DataModel::from_instances(RuntimeContext::Studio, arena).unwrap();
        assert_eq!(loaded.context(), RuntimeContext::Studio);
        assert_eq!(
            loaded
                .instances
                .get(loaded.get_service(ClassId::World).unwrap())
                .unwrap()
                .class,
            ClassId::World
        );
        let selection = loaded.get_service(ClassId::Selection).unwrap();
        assert!(matches!(
            loaded.instances.get(selection).unwrap().component,
            InstanceComponent::SelectionService(_)
        ));
    }
}
