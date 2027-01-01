use asterune_platform::time::{Duration, Instant};
use std::path::PathBuf;

use asterune_game_core::inspect::{self, Command, LiveSnapshot, STEP_SECONDS};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::reflection::{self, Variant};
use asterune_game_core::world::World;
use serde_json::json;

use crate::app::state::EngineState;

const CLOCK_EVERY: Duration = Duration::from_millis(100);
const SNAPSHOT_SHARE: f64 = 0.04;

pub(crate) struct Inspector {
    dir: Option<PathBuf>,
    paused: bool,
    speed: f32,
    steps: u32,
    frame: u64,
    live_rate: f32,
    snapshot_due: bool,
    last_snapshot: Option<Instant>,
    snapshot_cost: Duration,
    snapshot_serial: u64,
    last_clock: Option<Instant>,
    reported: Option<(u64, bool, u32)>,
    scenes_told: Option<u64>,
    writing: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
    release_on_resume: bool,
    overlay_shown: bool,
}

impl Inspector {
    pub(crate) fn from_environment() -> Self {
        let dir = asterune_env::INSPECT.os().map(PathBuf::from);
        if let Some(dir) = &dir
            && let Err(error) = asterune_platform::fs::create_dir_all(dir)
        {
            tracing::warn!("Live inspection off: {}: {error}", dir.display());
            return Self::off();
        }
        Self { dir, ..Self::off() }
    }

    fn off() -> Self {
        Self {
            dir: None,
            paused: false,
            speed: 1.0,
            steps: 0,
            frame: 0,
            live_rate: 0.0,
            snapshot_due: false,
            last_snapshot: None,
            snapshot_cost: Duration::ZERO,
            snapshot_serial: 0,
            last_clock: None,
            reported: None,
            scenes_told: None,
            writing: None,
            release_on_resume: false,
            overlay_shown: false,
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.dir.is_some()
    }
}

pub(crate) enum FramePlan {
    Run(f32),
    Hold,
}

impl EngineState {
    pub(crate) fn inspector_commands(&mut self) {
        if !self.inspector.active() {
            let _ = inspect::take_commands();
            return;
        }
        for command in inspect::take_commands() {
            self.inspector_apply(command);
        }
    }

    pub(crate) fn world_held(&self) -> bool {
        self.inspector.active() && self.inspector.paused && self.inspector.steps == 0
    }

    pub(crate) fn input_held_back(&mut self) {
        self.inspector.release_on_resume = true;
    }

    pub(crate) fn inspector_plan(&mut self, dt: f32) -> FramePlan {
        if !self.inspector.active() {
            return FramePlan::Run(dt);
        }
        if self.inspector.release_on_resume && !self.world_held() {
            self.inspector.release_on_resume = false;
            self.cancel_touches();
            self.controls.emulated_finger_down = false;
            self.gameplay().release_all_inputs();
            self.process_gui_pointer(crate::render::gui_input::GuiPointerEvent::Cancel);
        }
        let inspector = &mut self.inspector;
        if inspector.paused {
            if inspector.steps == 0 {
                return FramePlan::Hold;
            }
            inspector.steps -= 1;
            inspector.snapshot_due |= inspector.steps == 0;
            return FramePlan::Run(STEP_SECONDS);
        }
        FramePlan::Run(dt * inspector.speed)
    }

    pub(crate) fn inspector_speed(&self) -> f32 {
        if self.inspector.active() {
            self.inspector.speed
        } else {
            1.0
        }
    }

    pub(crate) fn inspector_ran(&mut self) {
        if self.inspector.active() {
            self.inspector.frame += 1;
        }
    }

    pub(crate) fn inspector_report(&mut self) {
        if !self.inspector.active() {
            return;
        }
        let now = Instant::now();
        let inspector = &mut self.inspector;
        let state = (inspector.frame, inspector.paused, inspector.speed.to_bits());
        let scenes = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            for scene in self.world.borrow().loaded_scenes() {
                scene.handle.hash(&mut hasher);
                format!("{:?}", scene.state).hash(&mut hasher);
            }
            hasher.finish()
        };
        let watching = {
            let world = self.world.borrow();
            world.watched_movement().is_some() || world.watching_camera()
        };
        self.draw_movement_overlay();
        let inspector = &mut self.inspector;
        let scenes_changed = inspector.scenes_told != Some(scenes);
        let changed = inspector.reported != Some(state) || scenes_changed;
        let due = inspector
            .last_clock
            .is_none_or(|last| now.duration_since(last) >= CLOCK_EVERY);
        if (changed && (due || inspector.paused || scenes_changed)) || (watching && due) {
            inspector.reported = Some(state);
            inspector.scenes_told = Some(scenes);
            inspector.last_clock = Some(now);
            let world = self.world.borrow();
            inspect::report(json!({
                "kind": "clock",
                "frame": inspector.frame,
                "time": world.clock(),
                "paused": inspector.paused,
                "speed": inspector.speed,
                "scenes": inspect::scenes_json(&world),
                "movement": world.movement_debug_json(),
                "camera": world.camera_debug_json(),
            }));
        }
        let inspector = &mut self.inspector;
        if let Some(writing) = &inspector.writing {
            match writing.try_recv() {
                Ok(Ok(record)) => {
                    inspector.writing = None;
                    inspector.snapshot_cost =
                        Duration::from_secs_f64(record["ms"].as_f64().unwrap_or_default() / 1000.0);
                    inspector.last_snapshot = Some(now);
                    inspect::report(record);
                }
                Ok(Err(error)) => {
                    inspector.writing = None;
                    tracing::warn!("Live snapshot not written: {error}");
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => inspector.writing = None,
            }
        }
        let live = !inspector.paused && inspector.live_rate > 0.0 && {
            let interval = (1.0 / f64::from(inspector.live_rate))
                .max(inspector.snapshot_cost.as_secs_f64() / SNAPSHOT_SHARE);
            inspector
                .last_snapshot
                .is_none_or(|last| now.duration_since(last).as_secs_f64() >= interval)
        };
        if (inspector.snapshot_due || live) && inspector.writing.is_none() {
            inspector.snapshot_due = false;
            self.write_live_snapshot();
        }
    }

    fn write_live_snapshot(&mut self) {
        let Some(dir) = self.inspector.dir.clone() else {
            return;
        };
        let frame = self.inspector.frame;
        let pending = LiveSnapshot::begin(&self.world.borrow(), frame);
        self.inspector.snapshot_serial += 1;
        let path = dir.join(format!(
            "live-{}-{}.astlive",
            asterune_platform::process_id(),
            self.inspector.snapshot_serial % 2
        ));
        let (send, receive) = std::sync::mpsc::channel();
        let spawned = asterune_platform::thread::start("live-snapshot", move || {
            let started = Instant::now();
            let answer = pending.finish().and_then(|snapshot| {
                snapshot
                    .write_to(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                Ok(json!({
                    "kind": "snapshot",
                    "path": path,
                    "frame": snapshot.frame,
                    "time": snapshot.clock,
                    "instances": snapshot.ids.len(),
                    "ms": started.elapsed().as_secs_f64() * 1000.0,
                }))
            });
            let _ = send.send(answer);
        });
        match spawned {
            Ok(()) => self.inspector.writing = Some(receive),
            Err(error) => tracing::warn!("Live snapshot not started: {error}"),
        }
    }

    fn draw_movement_overlay(&mut self) {
        let lines = self.world.borrow().movement_overlay();
        if lines.is_empty() && !self.inspector.overlay_shown {
            return;
        }
        let mut vertices = Vec::with_capacity(lines.len() * 2);
        for (start, end, colour) in lines {
            vertices.push(crate::render::OverlayVertex::new(start, colour));
            vertices.push(crate::render::OverlayVertex::new(end, colour));
        }
        self.inspector.overlay_shown = !vertices.is_empty();
        self.gfx.set_overlay_lines(&[], &vertices);
    }

    fn inspector_apply(&mut self, command: Command) {
        match command {
            Command::Watch { id } => {
                let mut world = self.world.borrow_mut();
                world.watch_movement(id);
                world.watch_camera(id);
            }
            Command::Solo { id } => self.world.borrow_mut().solo_camera_rig(id),
            Command::ScrubCamera { time } => {
                if self.world_held() {
                    self.world.borrow_mut().scrub_camera(time);
                    self.inspector.last_clock = None;
                }
            }
            Command::Pause => {
                self.inspector.paused = true;
                self.inspector.snapshot_due = true;
                self.inspector.steps = 0;
            }
            Command::Resume => {
                self.inspector.paused = false;
                self.inspector.steps = 0;
            }
            Command::Step { frames } => {
                self.inspector.paused = true;
                self.inspector.steps = self.inspector.steps.saturating_add(frames);
            }
            Command::Speed(speed) => self.inspector.speed = speed,
            Command::Snapshot => self.inspector.snapshot_due = true,
            Command::Live { rate } => self.inspector.live_rate = rate,
            Command::Set { id, values } => {
                let player = self.predicted_object();
                let mut world = self.world.borrow_mut();
                for (name, value) in values {
                    if let Err(reason) = write_live(&mut world, player, id, &name, value) {
                        refused(id, &name, &reason);
                        break;
                    }
                }
                drop(world);
                self.inspector.snapshot_due = true;
            }
            Command::SetComponent {
                id,
                component,
                field,
                value,
            } => {
                let mut world = self.world.borrow_mut();
                let arena = world.instances_mut();
                let written = match arena.component_key(&component) {
                    Some(key) if arena.has_component(id, key) => arena
                        .set_component_field_named(id, key, &field, value)
                        .map(drop)
                        .map_err(|error| error.to_string()),
                    _ => Err(format!("the instance has no {component} component")),
                };
                if let Err(reason) = written {
                    refused(id, &format!("{component}.{field}"), &reason);
                }
                drop(world);
                self.inspector.snapshot_due = true;
            }
            Command::SetAttribute { id, name, value } => {
                let written = self.world.borrow_mut().instances_mut().set_attribute(
                    id,
                    &name,
                    value.unwrap_or(Variant::Nil),
                );
                if let Err(error) = written {
                    refused(id, &name, &error.to_string());
                }
                self.inspector.snapshot_due = true;
            }
            Command::SetTags { id, tags } => {
                let mut world = self.world.borrow_mut();
                let arena = world.instances_mut();
                let had = arena.tags(id);
                let mut failed = None;
                for tag in had.iter().filter(|tag| !tags.contains(tag)) {
                    if let Err(error) = arena.remove_tag(id, tag) {
                        failed = Some(error.to_string());
                    }
                }
                for tag in tags.iter().filter(|tag| !had.contains(tag)) {
                    if let Err(error) = arena.add_tag(id, tag) {
                        failed = Some(error.to_string());
                    }
                }
                drop(world);
                if let Some(reason) = failed {
                    refused(id, "Tags", &reason);
                }
                self.inspector.snapshot_due = true;
            }
            Command::UnloadScene { handle } => {
                let handle = asterune_game_core::scene::live::SceneHandle::from_raw(handle);
                if !self.world.borrow_mut().unload_scene(handle) {
                    refused(0, "Scene", "that scene is not loaded");
                }
                self.inspector.snapshot_due = true;
            }
            Command::ReloadScene { handle } => {
                let handle = asterune_game_core::scene::live::SceneHandle::from_raw(handle);
                let mut world = self.world.borrow_mut();
                let Some(scene) = world.loaded_scene(handle).cloned() else {
                    drop(world);
                    refused(0, "Scene", "that scene is not loaded");
                    return;
                };
                world.unload_scene(handle);
                let again = if scene.main {
                    world.change_scene(&scene.key, scene.options.clone())
                } else {
                    world.load_scene(&scene.key, scene.options.clone())
                };
                drop(world);
                if let Err(reason) = again {
                    refused(0, "Scene", &reason);
                }
                self.inspector.snapshot_due = true;
            }
        }
    }
}

fn write_live(
    world: &mut World,
    player: Option<InstanceId>,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<(), String> {
    let before = world.world_pose(id);
    reflection::write(world.instances_mut(), id, name, value).map_err(|error| error.to_string())?;
    let (Some(before), Some(after)) = (before, world.world_pose(id)) else {
        return Ok(());
    };
    if before == after {
        return Ok(());
    }
    world.instances_mut().set_world_frame(id, before);
    if player.is_some_and(|player| player == id || world.controller_root(player) == Some(id)) {
        return Err("the server decides where the player is".to_owned());
    }
    world
        .set_object_world_frame(id, "Position", after)
        .map_err(|error| error.to_string())
}

fn refused(id: u64, property: &str, reason: &str) {
    inspect::report(json!({
        "kind": "refused",
        "id": id,
        "property": property,
        "reason": reason,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    const THERE: [f32; 3] = [40.0, 0.0, 0.0];

    #[test]
    fn live_move_rejects_server_controlled_player() {
        let mut world = World::new();
        let player = world.add_player_with_body(1, "A", Vec3::X).unwrap();
        let mut write = |name, value| write_live(&mut world, Some(player), player, name, value);
        assert!(write("Position", Variant::Vector3(THERE)).is_err());
        assert_eq!(write("Name", Variant::String("Ann".into())), Ok(()));
        assert_eq!(world.world_pose(player).unwrap().position, Vec3::X);
    }

    #[test]
    fn live_move_updates_player_body() {
        let mut world = World::new();
        let player = world.add_player_with_body(1, "A", Vec3::X).unwrap();
        let root = world.controller_root(player).unwrap();
        assert_ne!(root, player);
        for (tick, moved) in [(1, player), (3, root)] {
            let step = |world: &mut World, tick| {
                let input = world.sample_tick_input(player, tick).unwrap();
                let dt = asterune_game_core::world::TICK_DT;
                assert!(world.step_predicted(player, &input, dt));
            };
            step(&mut world, tick);
            let to = Vec3::from_array(THERE) * tick as f32;
            let y = world.world_pose(moved).unwrap().position.y;
            let value = Variant::Vector3([to.x, y, to.z]);
            assert_eq!(
                write_live(&mut world, None, moved, "Position", value),
                Ok(())
            );
            step(&mut world, tick + 1);
            for id in [player, root] {
                let at = world.world_pose(id).unwrap().position;
                assert!((at.x - to.x).abs() < 0.1, "{id} is at {at}, not {to}");
            }
        }
    }
}
