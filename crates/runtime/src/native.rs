mod chunks;
mod debug;
mod error;
mod events;
mod params;
mod plan;
mod remotes;
mod systems;
mod ui;

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;

pub use chunks::{
    Chunk, ChunkError, ChunkOf, ChunkQuery, ChunkTime, ColumnSet, IntoChunkSystems, Query, Read,
    Reads, With, Without, Write, Writes,
};
pub use error::{Error, PANICS_TO_PAUSE, catching_panics, guarded, short_path};
pub use events::{EventCursor, Events, Local, WorldEvent};
pub use params::{Res, ResMut, SystemParam};
pub use plan::NativeRuntime;
pub use remotes::{Message, Received, ReceivedState, Remote};
pub use systems::{IntoSystems, Started, derived_id};
pub use ui::{Connection, GuiEvent, GuiEventKind, GuiEvents, Ui};

pub use crate::schedule::{Role, Stage};
pub use crate::world_api::{WorldEdit, WorldRead};

pub type Install = fn(&mut App) -> Result;

pub fn recent_log() -> Vec<String> {
    asterune_log::recent()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[doc(hidden)]
pub fn log_line(level: LogLevel, message: fmt::Arguments<'_>, file: &'static str, line: u32) {
    let source = format!("{}:{line}", short_path(file));
    match level {
        LogLevel::Debug => {
            tracing::debug!(target: asterune_log::SCRIPT, source = %source, "{message}")
        }
        LogLevel::Info => {
            tracing::info!(target: asterune_log::SCRIPT, source = %source, "{message}")
        }
        LogLevel::Warn => {
            tracing::warn!(target: asterune_log::SCRIPT, source = %source, "{message}")
        }
        LogLevel::Error => {
            tracing::error!(target: asterune_log::SCRIPT, source = %source, "{message}")
        }
    }
}

pub struct ProfileScope(bool);

impl ProfileScope {
    pub fn new(label: &str) -> Self {
        let open = crate::profiler::sampler::scopes();
        if open {
            crate::profiler::sampler::scope_begin(label);
        }
        Self(open)
    }
}

impl Drop for ProfileScope {
    fn drop(&mut self) {
        if self.0 {
            crate::profiler::sampler::scope_end();
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ConsoleCommand {
    pub name: &'static str,
    pub help: &'static str,
    pub run: fn(&mut WorldEdit, &[&str]) -> std::result::Result<String, Error>,
}

#[derive(Clone, Copy, Debug)]
pub struct CoreScript {
    pub id: &'static str,
    pub package: Option<&'static str>,
    pub parent: Option<&'static str>,
    pub roles: &'static [Role],
    pub install: Install,
    pub source: &'static str,
}

pub type Result<T = (), E = Error> = std::result::Result<T, E>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SystemId(&'static str);

impl SystemId {
    pub fn new(id: &'static str) -> std::result::Result<Self, AppError> {
        let valid = id.split_once('.').is_some_and(|(package, name)| {
            let part = |text: &str| {
                !text.is_empty()
                    && text
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
            };
            part(package) && part(name)
        });
        if valid {
            Ok(Self(id))
        } else {
            Err(AppError::BadId(id))
        }
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for SystemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    BadId(&'static str),
    Duplicate(SystemId),
    UnknownSystem {
        system: SystemId,
        names: &'static str,
    },
    CrossStage {
        system: SystemId,
        other: SystemId,
    },
    Cycle(Vec<SystemId>),
    Conflict {
        system: SystemId,
        reason: String,
    },
    MissingResource {
        system: SystemId,
        resource: &'static str,
    },
    ChunkStage {
        system: SystemId,
        stage: Stage,
    },
    CoreScript {
        id: &'static str,
        reason: String,
    },
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId(id) => write!(
                f,
                "system id {id:?} is not <package>.<name>, e.g. \"spin.turn\""
            ),
            Self::Duplicate(id) => write!(f, "two systems are called {id}"),
            Self::UnknownSystem { system, names } => {
                write!(
                    f,
                    "{system} is ordered against {names:?}, which no system is called"
                )
            }
            Self::CrossStage { system, other } => write!(
                f,
                "{system} is ordered against {other}, which runs at a stage that cannot come in that order"
            ),
            Self::Cycle(ids) => {
                let names: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
                write!(f, "systems ordered in a circle: {}", names.join(" -> "))
            }
            Self::Conflict { system, reason } => write!(f, "{system}: {reason}"),
            Self::MissingResource { system, resource } => {
                write!(
                    f,
                    "{system} reads {resource}, which was never inserted (app.insert_resource)"
                )
            }
            Self::ChunkStage { system, stage } => write!(
                f,
                "{system} is a chunk system at {}; chunk systems run at BeforeAnimation, BeforeSimulation, Parallel, Update or Render",
                stage.label()
            ),
            Self::CoreScript { id, reason } => write!(f, "core script {id}: {reason}"),
        }
    }
}

impl std::error::Error for AppError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Time {
    dt: f32,
    elapsed: f64,
    frame: u64,
}

impl Time {
    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn elapsed(&self) -> f64 {
        self.elapsed
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub(crate) fn advance(&mut self, dt: f32) {
        self.dt = dt;
        self.elapsed += f64::from(dt);
        self.frame += 1;
    }
}

#[derive(Default)]
pub struct Resources {
    // Each value in its own cell, so a system's `Res<A>` and `ResMut<B>` can
    // be fetched together through `&Resources` without aliasing.
    values: HashMap<TypeId, (&'static str, Cell)>,
    survival: HashMap<TypeId, Survival>,
}

#[derive(Clone, Copy)]
enum Survival {
    Snapshot {
        id: &'static str,
        save: fn(&dyn Any) -> Option<serde_json::Value>,
        load: fn(serde_json::Value) -> std::result::Result<Box<dyn Any + Send + Sync>, String>,
    },
    Transient(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceFate {
    Restored(String),
    Reset { resource: String, reason: String },
    Incompatible { resource: String, reason: String },
}

struct Cell(std::cell::UnsafeCell<Box<dyn Any + Send + Sync>>);

// SAFETY: from `&Resources` safe code only gets shared borrows of values
// that are `Sync`. The one way to a mutable borrow through `&Resources` is
// `Resources::cell`, used only by `ResMut` while `NativeRuntime::run_stage`
// holds the runtime (and so the resources) exclusively.
unsafe impl Sync for Cell {}

type Load = fn(serde_json::Value) -> std::result::Result<Box<dyn Any + Send + Sync>, String>;

fn load_whole(
    saved: &serde_json::Value,
    save: fn(&dyn Any) -> Option<serde_json::Value>,
    load: Load,
) -> Option<Box<dyn Any + Send + Sync>> {
    let loaded = load(saved.clone()).ok()?;
    let keys = |value: &serde_json::Value| {
        value.as_object().map(|object| {
            object
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        })
    };
    (keys(&save(loaded.as_ref())?) == keys(saved)).then_some(loaded)
}

fn merge_fields(
    id: &str,
    fresh: serde_json::Value,
    saved: serde_json::Value,
    load: Load,
) -> (serde_json::Value, Vec<ResourceFate>) {
    let (fresh, saved) = match (fresh, saved) {
        (serde_json::Value::Object(fresh), serde_json::Value::Object(saved)) => (fresh, saved),
        (_, saved) => return (saved, Vec::new()),
    };
    let mut notes = Vec::new();
    let mut merged = fresh.clone();
    for name in fresh.keys() {
        if !saved.contains_key(name) {
            notes.push(ResourceFate::Reset {
                resource: format!("{id}.{name}"),
                reason: "the field is new in this build".to_owned(),
            });
        }
    }
    for (name, value) in saved {
        if !fresh.contains_key(&name) {
            notes.push(ResourceFate::Incompatible {
                resource: format!("{id}.{name}"),
                reason: "the field is not in this build".to_owned(),
            });
            continue;
        }
        let previous = merged.insert(name.clone(), value);
        if load(serde_json::Value::Object(merged.clone())).is_err() {
            if let Some(previous) = previous {
                merged.insert(name.clone(), previous);
            }
            notes.push(ResourceFate::Reset {
                resource: format!("{id}.{name}"),
                reason: "its saved value no longer fits its type".to_owned(),
            });
        }
    }
    (serde_json::Value::Object(merged), notes)
}

impl Resources {
    pub fn take<T: 'static>(&mut self) -> Option<T> {
        let (_, Cell(cell)) = self.values.remove(&TypeId::of::<T>())?;
        self.survival.remove(&TypeId::of::<T>());
        cell.into_inner().downcast::<T>().ok().map(|value| *value)
    }

    pub fn insert<T: Send + Sync + 'static>(&mut self, value: T) {
        self.values.insert(
            TypeId::of::<T>(),
            (
                std::any::type_name::<T>(),
                Cell(std::cell::UnsafeCell::new(Box::new(value))),
            ),
        );
    }

    pub fn insert_snapshot<T>(&mut self, id: &'static str, value: T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    {
        self.insert(value);
        self.survival.insert(
            TypeId::of::<T>(),
            Survival::Snapshot {
                id,
                save: |value| serde_json::to_value(value.downcast_ref::<T>()?).ok(),
                load: |value| {
                    serde_json::from_value::<T>(value)
                        .map(|value| Box::new(value) as Box<dyn Any + Send + Sync>)
                        .map_err(|error| error.to_string())
                },
            },
        );
    }

    pub fn insert_transient<T: Send + Sync + 'static>(&mut self, value: T, reason: &'static str) {
        self.insert(value);
        self.survival
            .insert(TypeId::of::<T>(), Survival::Transient(reason));
    }

    pub(crate) fn capture(&self) -> Vec<(String, serde_json::Value)> {
        let mut captured: Vec<(String, serde_json::Value)> = self
            .survival
            .iter()
            .filter_map(|(type_id, survival)| match survival {
                Survival::Snapshot { id, save, .. } => {
                    let cell = &self.values.get(type_id)?.1;
                    // SAFETY: no system runs while a snapshot is taken.
                    let value = unsafe { &*cell.0.get() };
                    Some(((*id).to_owned(), save(value.as_ref())?))
                }
                Survival::Transient(_) => None,
            })
            .collect();
        captured.sort_by(|a, b| a.0.cmp(&b.0));
        captured
    }

    pub(crate) fn restore(
        &mut self,
        mut captured: Vec<(String, serde_json::Value)>,
    ) -> Vec<ResourceFate> {
        let mut fates = Vec::new();
        for (type_id, (name, cell)) in &mut self.values {
            match self.survival.get(type_id).copied() {
                Some(Survival::Snapshot { id, save, load }) => {
                    let Some(index) = captured.iter().position(|(captured, _)| captured == id)
                    else {
                        fates.push(ResourceFate::Reset {
                            resource: id.to_owned(),
                            reason: "new in this build".to_owned(),
                        });
                        continue;
                    };
                    let (_, value) = captured.swap_remove(index);
                    if let Some(loaded) = load_whole(&value, save, load) {
                        *cell.0.get_mut() = loaded;
                        fates.push(ResourceFate::Restored(id.to_owned()));
                        continue;
                    }
                    let fresh = save(cell.0.get_mut().as_ref());
                    let (value, mut notes) = match fresh {
                        Some(fresh) => merge_fields(id, fresh, value, load),
                        None => (value, Vec::new()),
                    };
                    match load(value) {
                        Ok(value) => {
                            *cell.0.get_mut() = value;
                            fates.push(ResourceFate::Restored(id.to_owned()));
                            fates.append(&mut notes);
                        }
                        Err(reason) => fates.push(ResourceFate::Incompatible {
                            resource: id.to_owned(),
                            reason,
                        }),
                    }
                }
                Some(Survival::Transient(reason)) => fates.push(ResourceFate::Reset {
                    resource: (*name).to_owned(),
                    reason: reason.to_owned(),
                }),
                None => fates.push(ResourceFate::Reset {
                    resource: (*name).to_owned(),
                    reason: "not declared Snapshot or Transient".to_owned(),
                }),
            }
        }
        for (id, _) in captured {
            fates.push(ResourceFate::Incompatible {
                resource: id,
                reason: "this build has no such resource".to_owned(),
            });
        }
        fates.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        fates
    }

    pub fn get<T: 'static>(&self) -> Option<&T> {
        let cell = &self.values.get(&TypeId::of::<T>())?.1;
        // SAFETY: a mutable borrow of a value needs `&mut self` (or a
        // system's checked `ResMut`, during which no `&self` borrow is
        // handed out for the same type).
        unsafe { &*cell.0.get() }.downcast_ref()
    }

    pub fn get_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.values
            .get_mut(&TypeId::of::<T>())?
            .1
            .0
            .get_mut()
            .downcast_mut()
    }

    pub(crate) fn cell<T: 'static>(&self) -> Option<*mut T> {
        let cell = &self.values.get(&TypeId::of::<T>())?.1;
        // SAFETY: the cell's contents are only reached through this pointer
        // while the borrow check of the system's parameters holds.
        let value = unsafe { &mut *cell.0.get() };
        value.downcast_mut::<T>().map(|value| value as *mut T)
    }

    pub fn contains(&self, type_id: TypeId) -> bool {
        self.values.contains_key(&type_id)
    }

    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<_> = self.values.values().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names
    }
}

#[derive(Clone, Debug)]
pub struct Order {
    stage: Stage,
    after: Vec<&'static str>,
    before: Vec<&'static str>,
    roles: Option<Vec<Role>>,
}

impl Order {
    pub fn stage(stage: Stage) -> Self {
        Self {
            stage,
            after: Vec::new(),
            before: Vec::new(),
            roles: None,
        }
    }

    pub fn after(mut self, system: &'static str) -> Self {
        self.after.push(system);
        self
    }

    pub fn before(mut self, system: &'static str) -> Self {
        self.before.push(system);
        self
    }

    pub fn on(mut self, roles: &[Role]) -> Self {
        self.roles = Some(roles.to_vec());
        self
    }
}

type Run = Box<dyn FnMut(&mut params::Context<'_>) -> Result + Send + Sync>;

pub(crate) struct NativeSystem {
    pub(crate) id: SystemId,
    pub(crate) order: Order,
    pub(crate) access: Vec<params::Access>,
    pub(crate) run: Run,
    pub(crate) package: Option<&'static str>,
    pub(crate) core_script: Option<(&'static str, &'static str)>,
}

pub struct App {
    role: Role,
    systems: Vec<NativeSystem>,
    chunks: Vec<chunks::PendingChunk>,
    resources: Resources,
    core_scripts: Vec<CoreScript>,
    installing_package: Option<&'static str>,
    installing_script: Option<(&'static str, &'static str)>,
    movement_modes: Vec<crate::world::NativeMode>,
    camera_behaviours: Vec<crate::world::NativeCameraBehaviour>,
    components: Vec<crate::instance::ecs::ComponentDef>,
    console_commands: Vec<ConsoleCommand>,
}

impl App {
    pub fn new(role: Role) -> Self {
        let mut resources = Resources::default();
        resources.insert_snapshot("asterune.Time", Time::default());
        resources.insert_transient(GuiEvents::default(), "a frame's GUI events");
        resources.insert_transient(Ui::default(), "GUI connections are made again by install");
        Self {
            role,
            systems: Vec::new(),
            chunks: Vec::new(),
            resources,
            core_scripts: Vec::new(),
            installing_package: None,
            installing_script: None,
            movement_modes: Vec::new(),
            camera_behaviours: Vec::new(),
            components: Vec::new(),
            console_commands: Vec::new(),
        }
    }

    pub fn add_console_command(&mut self, command: ConsoleCommand) {
        self.console_commands
            .retain(|known| known.name != command.name);
        self.console_commands.push(command);
    }

    pub fn define_component(&mut self, definition: crate::instance::ecs::ComponentDef) {
        self.components
            .retain(|known| known.name != definition.name);
        self.components.push(definition);
    }

    pub fn components(&self) -> &[crate::instance::ecs::ComponentDef] {
        &self.components
    }

    pub fn define_movement_mode(
        &mut self,
        component: impl Into<String>,
        priority: i32,
        logic: impl crate::world::MovementModeLogic,
    ) -> &mut Self {
        let name: std::sync::Arc<str> = component.into().into();
        self.movement_modes.retain(|known| known.name != name);
        self.movement_modes.push(crate::world::NativeMode {
            name,
            priority,
            logic: Box::new(logic),
        });
        self
    }

    pub fn define_camera_behaviour(
        &mut self,
        component: impl Into<String>,
        stage: crate::world::CameraStage,
        logic: impl crate::world::CameraBehaviourLogic,
    ) -> &mut Self {
        let name: std::sync::Arc<str> = component.into().into();
        self.camera_behaviours.retain(|known| known.name != name);
        self.camera_behaviours
            .push(crate::world::NativeCameraBehaviour {
                name,
                stage,
                logic: Box::new(logic),
            });
        self
    }

    pub fn core_scripts(&self) -> &[CoreScript] {
        &self.core_scripts
    }

    pub fn add_core_scripts(&mut self, scripts: &[CoreScript]) -> &mut Self {
        self.core_scripts.extend_from_slice(scripts);
        self
    }

    pub fn remove_core_script(&mut self, id: &str) -> bool {
        if !self.core_scripts.iter().any(|script| script.id == id) {
            return false;
        }
        let mut gone = vec![id.to_owned()];
        while let Some(script) = self.core_scripts.iter().find(|script| {
            script
                .parent
                .is_some_and(|parent| gone.iter().any(|g| g == parent))
                && !gone.iter().any(|g| g == script.id)
        }) {
            gone.push(script.id.to_owned());
        }
        self.core_scripts
            .retain(|script| !gone.iter().any(|g| g == script.id));
        true
    }

    pub fn override_core_script(&mut self, id: &str, install: Install) -> bool {
        match self.core_scripts.iter_mut().find(|script| script.id == id) {
            Some(script) => {
                script.install = install;
                true
            }
            None => false,
        }
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn add_system<P>(
        &mut self,
        id: &'static str,
        stage: Stage,
        system: impl IntoSystem<P>,
    ) -> std::result::Result<(), AppError> {
        self.add_system_ordered(id, Order::stage(stage), system)
    }

    pub fn add_system_ordered<P>(
        &mut self,
        id: &'static str,
        order: Order,
        system: impl IntoSystem<P>,
    ) -> std::result::Result<(), AppError> {
        let id = SystemId::new(id)?;
        let (access, run) = system.into_system();
        self.push_system(id, order, access, run)
    }

    pub fn add_chunk_systems<M>(
        &mut self,
        stage: Stage,
        systems: impl chunks::IntoChunkSystems<M>,
    ) -> std::result::Result<&mut Self, AppError> {
        for (id, query, run) in systems.into_chunk_systems()? {
            if self.systems.iter().any(|system| system.id == id)
                || self.chunks.iter().any(|chunk| chunk.id == id)
            {
                return Err(AppError::Duplicate(id));
            }
            let phase =
                chunks::phase_of(stage).ok_or(AppError::ChunkStage { system: id, stage })?;
            self.chunks.push(chunks::PendingChunk {
                id,
                phase,
                query,
                run,
            });
        }
        Ok(self)
    }

    /// A chunk system with an ID and query of your own (a closure, or an
    /// ID that must not move with the code); [`App::add_chunk_systems`]
    /// takes both from the function.
    pub fn add_chunk_system(
        &mut self,
        id: &'static str,
        stage: Stage,
        query: Query,
        run: impl FnMut(ChunkTime, Chunk<'_>, &mut asterune_entities::CommandBuffer) -> Result
        + Send
        + Sync
        + 'static,
    ) -> std::result::Result<(), AppError> {
        let id = SystemId::new(id)?;
        if self.systems.iter().any(|system| system.id == id)
            || self.chunks.iter().any(|chunk| chunk.id == id)
        {
            return Err(AppError::Duplicate(id));
        }
        let phase = chunks::phase_of(stage).ok_or(AppError::ChunkStage { system: id, stage })?;
        self.chunks.push(chunks::PendingChunk {
            id,
            phase,
            query,
            run: Box::new(run),
        });
        Ok(())
    }

    pub fn insert_resource<T: Send + Sync + 'static>(&mut self, value: T) -> &mut Self {
        self.resources.insert(value);
        self
    }

    pub fn insert_state<T>(&mut self, value: T) -> &mut Self
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    {
        let id: &'static str = Box::leak(
            std::any::type_name::<T>()
                .replace("::", ".")
                .into_boxed_str(),
        );
        self.resources.insert_snapshot(id, value);
        self
    }

    pub fn insert_snapshot_resource<T>(&mut self, id: &'static str, value: T) -> &mut Self
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    {
        self.resources.insert_snapshot(id, value);
        self
    }

    pub fn insert_transient_resource<T: Send + Sync + 'static>(
        &mut self,
        value: T,
        reason: &'static str,
    ) -> &mut Self {
        self.resources.insert_transient(value, reason);
        self
    }

    pub fn resource<T: 'static>(&self) -> Option<&T> {
        self.resources.get()
    }

    pub fn resource_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.resources.get_mut()
    }

    pub fn finish(mut self) -> std::result::Result<NativeRuntime, AppError> {
        let scripts = std::mem::take(&mut self.core_scripts);
        let root_of = |script: &CoreScript| {
            let mut at = script;
            while let Some(parent) = at
                .parent
                .and_then(|parent| scripts.iter().find(|other| other.id == parent))
            {
                at = parent;
            }
            at.id
        };
        for script in &scripts {
            let runs = self.role == Role::Solo || script.roles.contains(&self.role);
            if runs {
                self.installing_package = script.package;
                self.installing_script = Some((script.id, root_of(script)));
                let installed = (script.install)(&mut self);
                self.installing_package = None;
                self.installing_script = None;
                installed.map_err(|error| AppError::CoreScript {
                    id: script.id,
                    reason: error.to_string(),
                })?;
            }
        }
        let mut runtime = plan::compile(self.role, self.systems, self.chunks, self.resources)?;
        runtime.set_movement_modes(self.movement_modes);
        runtime.set_camera_behaviours(self.camera_behaviours);
        runtime.set_components(self.components);
        runtime.set_console_commands(self.console_commands);
        Ok(runtime)
    }
}

pub trait IntoSystem<Params> {
    #[doc(hidden)]
    fn into_system(self) -> (Vec<params::Access>, Run);
}

pub trait SystemOutput {
    fn into_result(self) -> Result;
}

impl SystemOutput for () {
    fn into_result(self) -> Result {
        Ok(())
    }
}

impl<E: Into<Error>> SystemOutput for std::result::Result<(), E> {
    fn into_result(self) -> Result {
        self.map_err(Into::into)
    }
}

macro_rules! into_system {
    ($($param:ident),*) => {
        impl<Func, Out, $($param: SystemParam),*> IntoSystem<(Out, $($param,)*)> for Func
        where
            Func: Send + Sync + 'static,
            for<'a> &'a mut Func: FnMut($($param),*) -> Out + FnMut($($param::Item<'a>),*) -> Out,
            Out: SystemOutput,
        {
            #[allow(non_snake_case, unused_variables, unused_mut, clippy::too_many_arguments)]
            fn into_system(mut self) -> (Vec<params::Access>, Run) {
                fn call<Out, $($param),*>(mut f: impl FnMut($($param),*) -> Out, $($param: $param),*) -> Out {
                    f($($param),*)
                }
                let access = vec![$($param::access()),*];
                let mut state = ($($param::init(),)*);
                let run = Box::new(move |context: &mut params::Context<'_>| -> Result {
                    let context = &*context;
                    let ($($param,)*) = &mut state;
                    {
                        // SAFETY: nothing is fetched yet, so the scene is
                        // borrowed by no one.
                        let scene = unsafe { context.scene() };
                        $($param::prepare(&scene, $param);)*
                    }
                    // SAFETY: `params::check` refused overlapping parameters
                    // when the system was added, so the borrows these hand
                    // out never alias.
                    $(let $param = unsafe { $param::fetch(context, $param) };)*
                    call(&mut self, $($param),*).into_result()
                });
                (access, run)
            }
        }
    };
}

into_system!();
into_system!(A);
into_system!(A, B);
into_system!(A, B, C);
into_system!(A, B, C, D);
into_system!(A, B, C, D, E);
into_system!(A, B, C, D, E, F);

pub(crate) fn stage_of(phase: crate::system_phase::SystemPhase) -> Option<Stage> {
    use crate::system_phase::SystemPhase as P;
    match phase {
        P::BeforeAnimation => Some(Stage::BeforeAnimation),
        P::BeforeSimulation => Some(Stage::BeforeSimulation),
        P::Parallel => Some(Stage::Parallel),
        P::Update => Some(Stage::Update),
        P::Render => Some(Stage::Render),
        P::PhysicsStep | P::AfterPhysicsStep => None,
    }
}

impl crate::world::World {
    pub fn install_game(
        &mut self,
        role: Role,
        core_scripts: &[CoreScript],
        install: Install,
    ) -> Result {
        let mut app = App::new(role);
        app.add_core_scripts(core_scripts);
        install(&mut app)?;
        self.install_native(app.finish()?);
        Ok(())
    }

    pub fn install_native(&mut self, mut runtime: NativeRuntime) {
        let errors = runtime.chunk_errors();
        for pending in runtime.take_pending_chunks() {
            chunks::install(&mut self.entities, pending, errors.clone());
        }
        for definition in runtime.components().to_vec() {
            let name = definition.name.clone();
            if let Err(error) = self.instances_mut().define_component(definition) {
                tracing::error!("component {name} is not defined: {error}");
            }
        }
        self.native = Some(Box::new(runtime));
    }

    pub fn native(&self) -> Option<&NativeRuntime> {
        self.native.as_deref()
    }

    pub fn native_mut(&mut self) -> Option<&mut NativeRuntime> {
        self.native.as_deref_mut()
    }

    pub(crate) fn end_native_frame(&mut self) {
        if let Some(native) = &mut self.native {
            native.end_frame();
        }
    }

    pub(crate) fn begin_native_frame(&mut self, dt: f32) {
        if let Some(native) = &mut self.native {
            native.begin_frame(dt);
        }
    }

    pub(crate) fn run_native_stage(&mut self, stage: Stage) {
        let Some(mut native) = self.native.take() else {
            return;
        };
        native.run_stage(stage, self);
        self.native = Some(native);
    }
}
