use std::sync::Arc;

use glam::Vec3;

use crate::instance::InstanceId;
use crate::world::World;
use crate::world::motor::Mover;
use crate::world_api::MovementIntent;

pub struct ModeContext<'a> {
    pub world: &'a World,
    pub object: InstanceId,
    pub intent: MovementIntent,
    pub position: Vec3,
    pub velocity: Vec3,
    pub up: Vec3,
    pub grounded: bool,
    pub gravity: f32,
    pub mode: &'a str,
    pub root_motion: Option<Vec3>,
}

pub trait MovementModeLogic: Send + Sync + 'static {
    fn active(&mut self, movement: &ModeContext<'_>) -> bool;

    fn step(&mut self, movement: &ModeContext<'_>, dt: f32) -> Vec3;
}

pub(crate) struct NativeMode {
    pub(crate) name: Arc<str>,
    pub(crate) priority: i32,
    pub(crate) logic: Box<dyn MovementModeLogic>,
}

pub type CustomMove = (Arc<str>, Vec3);

impl World {
    pub fn set_custom_move(&mut self, controller: InstanceId, mode: Arc<str>, velocity: Vec3) {
        if !velocity.is_finite() {
            return;
        }
        if let Some(component) = self.controller_mut(controller) {
            component.runtime.custom_move = Some((mode, velocity));
        }
    }

    pub fn has_component_named(&self, object: InstanceId, name: &str) -> bool {
        self.instances()
            .component_key(name)
            .is_some_and(|key| self.instances().has_component(object, key))
    }

    pub(crate) fn mode_context<'a>(
        &'a self,
        controller: InstanceId,
        motor: &Mover,
        intent: MovementIntent,
        mode: &'a str,
    ) -> ModeContext<'a> {
        ModeContext {
            world: self,
            object: controller,
            intent,
            position: motor.position,
            velocity: motor.velocity,
            up: motor.up,
            grounded: motor.grounded,
            gravity: self.gravity_at(motor.position).length(),
            mode,
            root_motion: self
                .root_motion_velocity(controller)
                .map(|v| motor.orientation() * v),
        }
    }

    pub(crate) fn native_custom_move(
        &mut self,
        controller: InstanceId,
        motor: &Mover,
        intent: MovementIntent,
        dt: f32,
    ) -> Option<CustomMove> {
        if self
            .native
            .as_ref()
            .is_none_or(|native| native.movement_modes().is_empty())
        {
            return None;
        }
        let mut native = self.native.take()?;
        let current = self.movement_mode(controller);
        let mut chosen = None;
        for mode in native.movement_modes_mut() {
            if !self.has_component_named(controller, &mode.name) {
                continue;
            }
            let context = self.mode_context(controller, motor, intent, &current);
            let logic = &mut mode.logic;
            let outcome = crate::native::guarded(|| {
                Ok(logic.active(&context).then(|| logic.step(&context, dt)))
            });
            match outcome {
                Ok(Some(velocity)) if velocity.is_finite() => {
                    chosen = Some((mode.name.clone(), velocity));
                    break;
                }
                Ok(Some(_)) => {
                    tracing::error!("movement mode {} chose a non-finite velocity", mode.name)
                }
                Ok(None) => {}
                Err(error) => tracing::error!("movement mode {} failed: {error}", mode.name),
            }
        }
        self.native = Some(native);
        chosen
    }
}
