use asterune_platform::time::Instant;

use super::chunks::{ChunkErrors, PendingChunk};
use super::params::{Access, Context};
use super::{AppError, NativeSystem, Resources, Role, Stage, SystemId, Time};
use crate::world::World;

pub struct NativeRuntime {
    role: Role,
    stages: Vec<Vec<NativeSystem>>,
    resources: Resources,
    timings: Vec<(SystemId, f32)>,
    errors: Vec<(SystemId, String)>,
    failures: super::error::Failures,
    ran: [bool; Stage::ALL.len()],
    pending_chunks: Vec<PendingChunk>,
    chunk_errors: ChunkErrors,
    movement_modes: Vec<crate::world::NativeMode>,
    camera_behaviours: Vec<crate::world::NativeCameraBehaviour>,
    components: Vec<crate::instance::ecs::ComponentDef>,
    console_commands: Vec<super::ConsoleCommand>,
    gui_input_cursor: Option<u64>,
}

const KEPT_ERRORS: usize = 64;

fn stage_index(stage: Stage) -> usize {
    Stage::ALL
        .iter()
        .position(|&s| s == stage)
        .expect("every stage is in ALL")
}

pub(super) fn compile(
    role: Role,
    systems: Vec<NativeSystem>,
    pending_chunks: Vec<PendingChunk>,
    resources: Resources,
) -> Result<NativeRuntime, AppError> {
    let systems: Vec<NativeSystem> = systems
        .into_iter()
        .filter(|system| {
            system
                .order
                .roles
                .as_ref()
                .is_none_or(|roles| roles.contains(&role) || role == Role::Solo)
        })
        .collect();
    for system in &systems {
        for access in &system.access {
            if let Access::Resource { id, name, .. } = access
                && !resources.contains(*id)
            {
                return Err(AppError::MissingResource {
                    system: system.id,
                    resource: name,
                });
            }
        }
    }
    let find = |name: &'static str, from: SystemId| -> Result<usize, AppError> {
        systems
            .iter()
            .position(|system| system.id.as_str() == name)
            .ok_or(AppError::UnknownSystem {
                system: from,
                names: name,
            })
    };
    // Edges `a -> b`: a runs before b. Across stages an edge must agree with
    // the stages' order (and then says nothing more); within one it orders.
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); systems.len()];
    for (index, system) in systems.iter().enumerate() {
        for &name in &system.order.after {
            let other = find(name, system.id)?;
            add_edge(&systems, &mut edges, other, index)?;
        }
        for &name in &system.order.before {
            let other = find(name, system.id)?;
            add_edge(&systems, &mut edges, index, other)?;
        }
    }
    let order = topological(&systems, &edges)?;
    super::debug::keep();
    let mut stages: Vec<Vec<NativeSystem>> = Stage::ALL.iter().map(|_| Vec::new()).collect();
    let mut slots: Vec<Option<NativeSystem>> = systems.into_iter().map(Some).collect();
    for index in order {
        let system = slots[index].take().expect("each system once");
        stages[stage_index(system.order.stage)].push(system);
    }
    Ok(NativeRuntime {
        role,
        stages,
        resources,
        timings: Vec::new(),
        errors: Vec::new(),
        failures: Default::default(),
        ran: [false; Stage::ALL.len()],
        pending_chunks,
        chunk_errors: ChunkErrors::default(),
        movement_modes: Vec::new(),
        camera_behaviours: Vec::new(),
        components: Vec::new(),
        console_commands: Vec::new(),
        gui_input_cursor: None,
    })
}

fn add_edge(
    systems: &[NativeSystem],
    edges: &mut [Vec<usize>],
    first: usize,
    then: usize,
) -> Result<(), AppError> {
    let (a, b) = (systems[first].order.stage, systems[then].order.stage);
    if a > b {
        return Err(AppError::CrossStage {
            system: systems[then].id,
            other: systems[first].id,
        });
    }
    if a == b && !edges[first].contains(&then) {
        edges[first].push(then);
    }
    Ok(())
}

fn topological(systems: &[NativeSystem], edges: &[Vec<usize>]) -> Result<Vec<usize>, AppError> {
    let mut incoming = vec![0usize; systems.len()];
    for targets in edges {
        for &target in targets {
            incoming[target] += 1;
        }
    }
    let mut ready: std::collections::BTreeSet<usize> = (0..systems.len())
        .filter(|&index| incoming[index] == 0)
        .collect();
    let mut order = Vec::with_capacity(systems.len());
    while let Some(next) = ready.pop_first() {
        order.push(next);
        for &target in &edges[next] {
            incoming[target] -= 1;
            if incoming[target] == 0 {
                ready.insert(target);
            }
        }
    }
    if order.len() < systems.len() {
        let mut cycle: Vec<SystemId> = (0..systems.len())
            .filter(|&index| incoming[index] > 0)
            .map(|index| systems[index].id)
            .collect();
        cycle.sort();
        return Err(AppError::Cycle(cycle));
    }
    Ok(order)
}

impl NativeRuntime {
    pub fn role(&self) -> Role {
        self.role
    }

    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    pub fn resources_mut(&mut self) -> &mut Resources {
        &mut self.resources
    }

    pub fn begin_frame(&mut self, dt: f32) {
        if let Some(time) = self.resources.get_mut::<Time>() {
            time.advance(dt);
        }
        self.timings.clear();
        self.ran = [false; Stage::ALL.len()];
        self.read_chunk_outcomes();
        self.failures.sum_up(Instant::now());
    }

    fn read_chunk_outcomes(&mut self) {
        let outcomes = std::mem::take(
            &mut self
                .chunk_errors
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .outcomes,
        );
        if outcomes.is_empty() {
            return;
        }
        for (system, outcome) in outcomes {
            match outcome {
                Ok(()) => self.failures.ran(system),
                Err(error) => self.fail(system, &error),
            }
        }
        self.chunk_errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .paused = self.failures.paused_systems().into_iter().collect();
    }

    pub(crate) fn fail(&mut self, system: SystemId, error: &super::Error) {
        let reported = self.failures.report(system, error);
        if self.errors.len() == KEPT_ERRORS {
            self.errors.remove(0);
        }
        self.errors.push((system, reported.text));
    }

    pub fn paused_systems(&self) -> Vec<SystemId> {
        self.failures.paused_systems()
    }

    pub fn end_frame(&mut self) {
        if let Some(events) = self.resources.get_mut::<super::GuiEvents>() {
            events.end_frame();
        }
    }

    pub fn has_systems(&self, stage: Stage) -> bool {
        !self.stages[stage_index(stage)].is_empty()
    }

    pub fn run_stage(&mut self, stage: Stage, world: &mut World) {
        let index = stage_index(stage);
        if std::mem::replace(&mut self.ran[index], true) {
            return;
        }
        self.read_gui_input(world);
        if stage == Stage::Events {
            self.dispatch_gui_events(world);
        }
        let drawing = stage == Stage::Render && self.role != Role::Server;
        let systems = &mut self.stages[index];
        if systems.is_empty() {
            return;
        }
        let mut failed = Vec::new();
        for system in systems.iter_mut() {
            if self.failures.paused(system.id) {
                continue;
            }
            if system
                .package
                .is_some_and(|package| !world.uses_package(package))
                || system
                    .core_script
                    .is_some_and(|(id, root)| world.native_left_out(id, root))
            {
                continue;
            }
            let started = Instant::now();
            let _scope = super::ProfileScope::new(system.id.as_str());
            let _running = super::debug::Running::note(world);
            let result = super::guarded(|| {
                let mut context = Context::new(world, &self.resources, drawing);
                (system.run)(&mut context)
            });
            self.timings
                .push((system.id, started.elapsed().as_secs_f32() * 1000.0));
            match result {
                Ok(()) => self.failures.ran(system.id),
                Err(error) => failed.push((system.id, error)),
            }
        }
        for (system, error) in failed {
            self.fail(system, &error);
        }
    }

    fn read_gui_input(&mut self, world: &World) {
        use super::GuiEventKind as G;
        use crate::world::gui_input::GuiInputKind as K;
        let log = world.gui_input();
        let Some(cursor) = self.gui_input_cursor.replace(log.end()) else {
            return;
        };
        let Some(events) = self.resources.get_mut::<super::GuiEvents>() else {
            return;
        };
        for event in log.since(cursor) {
            let kind = match event.kind {
                K::Activated => G::Activated,
                K::PointerEntered { .. } => G::PointerEntered,
                K::PointerExited { .. } => G::PointerExited,
                K::Pressed { .. } => G::Pressed,
                K::Released { .. } => G::Released,
                K::Focused => G::Focused,
                K::FocusLost {
                    enter_pressed: true,
                    ..
                } => G::Submitted,
                K::FocusLost {
                    enter_pressed: false,
                    ..
                } => G::FocusLost,
                K::Key(chord) => G::Key(chord),
                _ => continue,
            };
            events.push(super::GuiEvent {
                target: event.target,
                kind,
            });
        }
    }

    pub fn push_gui_event(&mut self, event: super::GuiEvent) {
        if let Some(events) = self.resources.get_mut::<super::GuiEvents>() {
            events.push(event);
        }
    }

    fn dispatch_gui_events(&mut self, world: &mut World) {
        let Some(events) = self
            .resources
            .get_mut::<super::GuiEvents>()
            .map(|events| events.take())
        else {
            return;
        };
        if let Some(ui) = self.resources.get_mut::<super::Ui>()
            && !ui.is_empty()
        {
            let mut scene = crate::world_api::WorldEdit::new(world);
            let errors = ui.dispatch(&events, &mut scene);
            let id = super::SystemId::new("asterune.ui").expect("a valid id");
            for error in errors {
                self.fail(id, &error);
            }
        }
        if let Some(store) = self.resources.get_mut::<super::GuiEvents>() {
            store.restore(events);
        }
    }

    pub fn order(&self) -> Vec<(Stage, SystemId)> {
        Stage::ALL
            .iter()
            .zip(&self.stages)
            .flat_map(|(stage, systems)| systems.iter().map(|system| (*stage, system.id)))
            .collect()
    }

    pub fn schedule_rows(&self) -> Vec<serde_json::Value> {
        let mut order = 0;
        let mut rows = Vec::new();
        for (stage, systems) in Stage::ALL.iter().zip(&self.stages) {
            for system in systems {
                order += 1;
                let time = self
                    .timings
                    .iter()
                    .find(|(id, _)| *id == system.id)
                    .map_or(0.0, |(_, ms)| f64::from(*ms));
                let paused = self.failures.paused(system.id);
                rows.push(serde_json::json!({
                    "Name": system.id.as_str(),
                    "Path": "",
                    "Kind": "Rust",
                    "Stage": stage.label(),
                    "Phase": "",
                    "Order": order,
                    "TimeMs": time,
                    "AverageMs": time,
                    "Rows": 0,
                    "Reads": [],
                    "Writes": [],
                    "Errors": self.failures.of(system.id).into_iter().map(|(message, count)| serde_json::json!({ "Message": message, "Count": count })).collect::<Vec<_>>(),
                    "Status": if paused {
                        format!("Paused: it panicked {} times in a row; it runs again once the game is built again", super::PANICS_TO_PAUSE)
                    } else {
                        "Running".to_owned()
                    },
                    "Interval": 0,
                    "Sets": [],
                    "Parallel": false,
                }));
            }
        }
        rows
    }

    pub fn timings(&self) -> &[(SystemId, f32)] {
        &self.timings
    }

    pub fn take_errors(&mut self) -> Vec<(SystemId, String)> {
        self.read_chunk_outcomes();
        std::mem::take(&mut self.errors)
    }

    pub(super) fn set_movement_modes(&mut self, mut modes: Vec<crate::world::NativeMode>) {
        modes.sort_by_key(|mode| std::cmp::Reverse(mode.priority));
        self.movement_modes = modes;
    }

    pub(crate) fn movement_modes(&self) -> &[crate::world::NativeMode] {
        &self.movement_modes
    }

    pub(crate) fn movement_modes_mut(&mut self) -> &mut [crate::world::NativeMode] {
        &mut self.movement_modes
    }

    pub(super) fn set_camera_behaviours(
        &mut self,
        behaviours: Vec<crate::world::NativeCameraBehaviour>,
    ) {
        self.camera_behaviours = behaviours;
    }

    pub(crate) fn camera_behaviours(&self) -> &[crate::world::NativeCameraBehaviour] {
        &self.camera_behaviours
    }

    pub(crate) fn camera_behaviours_mut(&mut self) -> &mut [crate::world::NativeCameraBehaviour] {
        &mut self.camera_behaviours
    }

    pub(super) fn set_components(&mut self, components: Vec<crate::instance::ecs::ComponentDef>) {
        self.components = components;
    }

    pub(super) fn set_console_commands(&mut self, commands: Vec<super::ConsoleCommand>) {
        self.console_commands = commands;
    }

    pub fn console_commands(&self) -> &[super::ConsoleCommand] {
        &self.console_commands
    }

    pub fn components(&self) -> &[crate::instance::ecs::ComponentDef] {
        &self.components
    }

    pub(super) fn take_pending_chunks(&mut self) -> Vec<PendingChunk> {
        std::mem::take(&mut self.pending_chunks)
    }

    pub(super) fn chunk_errors(&self) -> ChunkErrors {
        self.chunk_errors.clone()
    }
}
