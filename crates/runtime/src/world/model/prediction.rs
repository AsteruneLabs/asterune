use std::collections::{BTreeMap, HashSet, VecDeque};

use asterune_game_protocol::prediction::{
    dequantize_direction, dequantize_room_step, dequantize_velocity, dequantize_yaw,
    quantize_direction, quantize_room_step, quantize_velocity, quantize_yaw,
};
use asterune_game_protocol::{ObjectState, RemoteValue, TickInput, Vec3 as NetVec3};
use glam::Vec3;

use crate::WorldRef;
use crate::instance::ecs::FieldValue;
use crate::instance::{InstanceId, LayeredMove};
use crate::world::CharacterStateType;
use crate::world::model::World;
use crate::world::motor::{MOTOR_FIXED_DT, Mover};

pub const TICK_DT: f32 = 1.0 / asterune_game_protocol::SERVER_TICK_RATE as f32;
pub const INPUT_REDUNDANCY: usize = 6;
pub const INPUT_SEND_EVERY: u32 = 2;
const AGREE_POSITION: f32 = 0.02;
const AGREE_VELOCITY: f32 = 0.1;
const HISTORY: usize = 120;
const MAX_CATCH_UP: usize = 4;
const BACKLOG: usize = JITTER_TICKS + 2 * INPUT_SEND_EVERY as usize;
const SEND_EVERY: u32 = 2;
const JITTER_TICKS: usize = 4;
const MAX_WAIT: u32 = 6;
const MAX_CUSTOM: usize = 16;

#[derive(Clone)]
pub struct MovementSnapshot {
    motor: Option<Box<Mover>>,
    moves: Vec<LayeredMove>,
    airtime: f32,
    custom_state: Vec<(String, RemoteValue)>,
    fields: Vec<(String, FieldValue)>,
}

impl World {
    pub fn is_predicted_movement(&self, controller: InstanceId) -> bool {
        self.predicted_movements.contains(&controller)
    }

    pub fn set_predicted_movement(&mut self, controller: InstanceId, predicted: bool) {
        if predicted {
            self.predicted_movements.insert(controller);
        } else {
            self.predicted_movements.remove(&controller);
        }
    }

    pub fn predicted_movements(&self) -> &HashSet<InstanceId> {
        &self.predicted_movements
    }

    pub fn is_predicted_part(&self, id: InstanceId) -> bool {
        if self.predicted_movements.is_empty() {
            return false;
        }
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            if self.predicted_movements.contains(&current) {
                return true;
            }
            cursor = self.node(current).and_then(|node| node.parent);
        }
        false
    }

    pub fn snapshot_movement(&self, controller: InstanceId) -> Option<MovementSnapshot> {
        let component = self.controller(controller)?;
        Some(MovementSnapshot {
            motor: component.runtime.motor.clone(),
            moves: component.runtime.moves.clone(),
            airtime: component.runtime.airtime,
            custom_state: component.runtime.custom_state.clone(),
            fields: self.predicted_fields(controller),
        })
    }

    pub fn restore_movement(&mut self, controller: InstanceId, snapshot: &MovementSnapshot) {
        if let Some(component) = self.controller_mut(controller) {
            component.runtime.motor = snapshot.motor.clone();
            component.runtime.moves = snapshot.moves.clone();
            component.runtime.airtime = snapshot.airtime;
            component.runtime.custom_state = snapshot.custom_state.clone();
        }
        self.restore_predicted_fields(controller, &snapshot.fields);
    }

    fn predicted_fields(&self, object: InstanceId) -> Vec<(String, FieldValue)> {
        let instances = self.instances();
        let mut fields = Vec::new();
        for key in instances.component_keys_of(object) {
            let Some(schema) = instances.components().definition(key) else {
                continue;
            };
            if !schema.fields.iter().any(|field| field.predicted) {
                continue;
            }
            let Some(values) = instances.component_values(object, key) else {
                continue;
            };
            for (field, value) in schema.fields.iter().zip(values) {
                if field.predicted {
                    fields.push((format!("{}.{}", schema.name, field.name), value));
                }
            }
        }
        fields
    }

    fn restore_predicted_fields(&mut self, object: InstanceId, fields: &[(String, FieldValue)]) {
        for (path, value) in fields {
            let Some((component, field)) = path.split_once('.') else {
                continue;
            };
            let Some(key) = self.instances().component_key(component) else {
                continue;
            };
            let _ =
                self.instances_mut()
                    .set_component_field_named(object, key, field, value.clone());
        }
    }

    pub fn predicted_state(&self, controller: InstanceId, tick: u32) -> Option<ObjectState> {
        let component = self.controller(controller)?;
        let motor = component.runtime.motor.as_deref()?;
        let fields = self.predicted_fields(controller);
        Some(ObjectState {
            tick,
            position: NetVec3(motor.position.to_array()),
            velocity: quantize_velocity(motor.velocity.to_array()),
            yaw: quantize_yaw(motor.yaw),
            flags: if motor.grounded {
                ObjectState::GROUNDED
            } else {
                0
            },
            state: motor.state as u8,
            airtime: (component.runtime.airtime * 1000.0).clamp(0.0, 65535.0) as u16,
            fields: if fields.is_empty() {
                Vec::new()
            } else {
                serde_json::to_vec(&fields).unwrap_or_default()
            },
            custom: component.runtime.custom_state.clone(),
        })
    }

    pub fn apply_predicted_state(&mut self, controller: InstanceId, state: &ObjectState) {
        let fields = state_fields(state);
        if let Some(component) = self.controller_mut(controller) {
            if let Some(motor) = component.runtime.motor.as_deref_mut() {
                motor.position = Vec3::from_array(state.position.0);
                motor.velocity = Vec3::from_array(dequantize_velocity(state.velocity));
                motor.yaw = dequantize_yaw(state.yaw);
                motor.grounded = state.grounded();
                if let Some(motor_state) = CharacterStateType::from_u8(state.state) {
                    motor.state = motor_state;
                }
            }
            component.runtime.airtime = f32::from(state.airtime) / 1000.0;
            component.runtime.custom_state = state.custom.clone();
        }
        self.restore_predicted_fields(controller, &fields);
    }

    pub fn sample_tick_input(&self, controller: InstanceId, tick: u32) -> Option<TickInput> {
        let component = self.controller(controller)?;
        let input = component.input;
        let yaw = input
            .camera_yaw
            .or_else(|| self.camera_look_yaw())
            .unwrap_or(0.0);
        Some(TickInput {
            tick,
            direction: quantize_direction(input.direction.to_array()),
            flags: if input.jump { TickInput::JUMP } else { 0 }
                | if input.camera_relative {
                    TickInput::RELATIVE
                } else {
                    0
                }
                | if input.face_camera {
                    TickInput::FACE_CAMERA
                } else {
                    0
                },
            camera_yaw: quantize_yaw(yaw),
            room_step: quantize_room_step([input.room_step.x, input.room_step.z]),
            custom: component.runtime.custom_input.clone(),
        })
    }

    pub fn step_predicted(&mut self, controller: InstanceId, input: &TickInput, dt: f32) -> bool {
        let scripts_yaw = self.install_tick_input(controller, input);
        self.step_installed_tick(controller, dt, scripts_yaw)
    }

    pub fn install_tick_input(
        &mut self,
        controller: InstanceId,
        input: &TickInput,
    ) -> Option<Option<f32>> {
        let component = self.controller_mut(controller)?;
        component.input.direction = Vec3::from_array(dequantize_direction(input.direction));
        component.input.jump = input.jump();
        component.input.camera_relative = input.relative();
        component.input.face_camera = input.face_camera();
        let [x, z] = dequantize_room_step(input.room_step);
        component.input.room_step = Vec3::new(x, 0.0, z);
        component.runtime.custom_input = input.custom.clone();
        Some(
            component
                .input
                .camera_yaw
                .replace(dequantize_yaw(input.camera_yaw)),
        )
    }

    pub fn step_installed_tick(
        &mut self,
        controller: InstanceId,
        dt: f32,
        scripts_yaw: Option<Option<f32>>,
    ) -> bool {
        self.step_input(controller, dt, scripts_yaw, true)
    }

    fn step_input(
        &mut self,
        controller: InstanceId,
        dt: f32,
        scripts_yaw: Option<Option<f32>>,
        apply_pushes: bool,
    ) -> bool {
        let restore = |world: &mut Self| {
            if let (Some(yaw), Some(component)) = (scripts_yaw, world.controller_mut(controller)) {
                component.input.camera_yaw = yaw;
            }
        };
        let Some(root) = self.controller_root(controller) else {
            restore(self);
            return false;
        };
        if scripts_yaw.is_none() {
            return false;
        }
        self.refresh_movement_collider_index();
        let Some(index) = self.movement_collider_index.take() else {
            restore(self);
            return false;
        };
        let slices = ((dt / MOTOR_FIXED_DT).ceil() as usize).clamp(1, 8);
        let step = self.step_controller(
            controller,
            root,
            &index,
            slices,
            dt.max(0.0) / slices as f32,
            apply_pushes,
        );
        restore(self);
        self.movement_collider_index = Some(index);
        self.note_controller_steps(step.into_iter().collect());
        true
    }
}

struct Predicted {
    input: TickInput,
    after: MovementSnapshot,
}

pub type BeforeTick<'a> = &'a mut dyn FnMut(f32);

pub struct PredictionClient {
    pub object: InstanceId,
    next_tick: u32,
    history: VecDeque<Predicted>,
    pub corrections: u32,
}

impl PredictionClient {
    pub fn new(object: InstanceId) -> Self {
        Self {
            object,
            next_tick: 1,
            history: VecDeque::new(),
            corrections: 0,
        }
    }

    pub fn tick(&mut self, world: &WorldRef, dt: f32, before: BeforeTick<'_>) -> Option<TickInput> {
        let input = world
            .borrow()
            .sample_tick_input(self.object, self.next_tick)?;
        before(dt);
        let mut world = world.borrow_mut();
        if !world.step_predicted(self.object, &input, dt) {
            return None;
        }
        let after = world.snapshot_movement(self.object)?;
        self.next_tick = self.next_tick.wrapping_add(1);
        self.history.push_back(Predicted {
            input: input.clone(),
            after,
        });
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
        Some(input)
    }

    pub fn send_due(&self) -> bool {
        self.next_tick
            .wrapping_sub(1)
            .is_multiple_of(INPUT_SEND_EVERY)
    }

    pub fn inputs_to_send(&self) -> Vec<TickInput> {
        let skip = self.history.len().saturating_sub(INPUT_REDUNDANCY);
        self.history
            .iter()
            .skip(skip)
            .map(|tick| tick.input.clone())
            .collect()
    }

    pub fn reconcile(
        &mut self,
        world: &WorldRef,
        state: &ObjectState,
        dt: f32,
        before: BeforeTick<'_>,
    ) -> Option<Vec3> {
        let at = self
            .history
            .iter()
            .position(|tick| tick.input.tick == state.tick)?;
        if agrees(&self.history[at].after, state) {
            self.history.drain(..=at);
            return None;
        }
        let start = {
            let mut world = world.borrow_mut();
            let start = world
                .controller_motion(self.object)
                .map(|motor| motor.position)?;
            world.restore_movement(self.object, &self.history[at].after);
            world.apply_predicted_state(self.object, state);
            if let Some(snapshot) = world.snapshot_movement(self.object) {
                self.history[at].after = snapshot;
            }
            start
        };
        let live_room = world
            .borrow()
            .controller(self.object)
            .map(|component| (component.input.room_step, component.runtime.room_step_taken));
        for index in at + 1..self.history.len() {
            let input = self.history[index].input.clone();
            let scripts_yaw = world.borrow_mut().install_tick_input(self.object, &input);
            before(dt);
            let mut world = world.borrow_mut();
            world.step_input(self.object, dt, scripts_yaw, false);
            if let Some(snapshot) = world.snapshot_movement(self.object) {
                self.history[index].after = snapshot;
            }
        }
        if let Some((step, taken)) = live_room
            && let Some(component) = world.borrow_mut().controller_mut(self.object)
        {
            component.input.room_step = step;
            component.runtime.room_step_taken = taken;
        }
        let replayed = self.history.len() - at - 1;
        self.history.drain(..=at);
        self.corrections += 1;
        let mut world = world.borrow_mut();
        let offset = world
            .controller_motion(self.object)
            .map(|motor| motor.position)?
            - start;
        world.note_controller_corrected(self.object, "Prediction", offset);
        world.trace_correction(self.object, offset.length(), replayed);
        Some(offset)
    }
}

fn agrees(predicted: &MovementSnapshot, state: &ObjectState) -> bool {
    let motor_agrees = predicted.motor.as_deref().is_some_and(|motor| {
        motor.position.distance(Vec3::from_array(state.position.0)) <= AGREE_POSITION
            && motor
                .velocity
                .distance(Vec3::from_array(dequantize_velocity(state.velocity)))
                <= AGREE_VELOCITY
    });
    motor_agrees
        && predicted.custom_state == state.custom
        && state_fields(state) == predicted.fields
}

fn state_fields(state: &ObjectState) -> Vec<(String, FieldValue)> {
    if state.fields.is_empty() {
        Vec::new()
    } else {
        serde_json::from_slice(&state.fields).unwrap_or_default()
    }
}

pub struct PredictionServer {
    pub object: InstanceId,
    pending: BTreeMap<u32, TickInput>,
    next: Option<u32>,
    last: Option<TickInput>,
    since_sent: u32,
    guessed: bool,
    waited: u32,
}

impl PredictionServer {
    pub fn new(object: InstanceId) -> Self {
        Self {
            object,
            pending: BTreeMap::new(),
            next: None,
            last: None,
            since_sent: 0,
            guessed: false,
            waited: 0,
        }
    }

    pub fn receive(&mut self, inputs: Vec<TickInput>) {
        for mut input in inputs {
            if self
                .next
                .is_some_and(|next| input.tick.wrapping_sub(next) >= 0x8000_0000)
            {
                continue;
            }
            if self
                .next
                .is_some_and(|next| input.tick.wrapping_sub(next) > HISTORY as u32 * 4)
            {
                continue;
            }
            let direction = Vec3::from_array(dequantize_direction(input.direction));
            if direction.length() > 1.0 {
                input.direction = quantize_direction(direction.normalize_or_zero().to_array());
            }
            input.custom.truncate(MAX_CUSTOM);
            self.pending.entry(input.tick).or_insert(input);
        }
        while self.pending.len() > HISTORY * 2 {
            self.pending.pop_last();
        }
    }

    fn take_ticks(&mut self) -> Vec<TickInput> {
        if self.next.is_none() {
            if self.pending.len() < JITTER_TICKS {
                return Vec::new();
            }
            self.next = self.pending.keys().next().copied();
        }
        let Some(mut next) = self.next else {
            return Vec::new();
        };
        let steps = if self.pending.len() > BACKLOG {
            MAX_CATCH_UP
        } else {
            1
        };
        let mut ticks = Vec::new();
        for step in 0..steps {
            let input = match self.pending.remove(&next) {
                Some(input) => {
                    self.waited = 0;
                    input
                }
                None if step == 0 && self.waited < MAX_WAIT => {
                    self.waited += 1;
                    break;
                }
                None if step == 0 => {
                    self.waited = 0;
                    let Some(mut repeated) = self.last.clone() else {
                        break;
                    };
                    self.guessed = true;
                    repeated.tick = next;
                    repeated.flags &= !TickInput::JUMP;
                    repeated
                }
                None => break,
            };
            self.last = Some(input.clone());
            ticks.push(input);
            next = next.wrapping_add(1);
        }
        self.next = Some(next);
        ticks
    }

    pub fn step(
        &mut self,
        world: &WorldRef,
        dt: f32,
        before: BeforeTick<'_>,
    ) -> Option<ObjectState> {
        let ticks = self.take_ticks();
        let last = ticks.last()?.tick;
        for input in &ticks {
            let scripts_yaw = world.borrow_mut().install_tick_input(self.object, input);
            before(dt);
            world
                .borrow_mut()
                .step_installed_tick(self.object, dt, scripts_yaw);
        }
        self.since_sent += 1;
        if self.since_sent < SEND_EVERY && !self.guessed {
            return None;
        }
        self.since_sent = 0;
        self.guessed = false;
        world.borrow().predicted_state(self.object, last)
    }
}

#[cfg(test)]
mod tests;
