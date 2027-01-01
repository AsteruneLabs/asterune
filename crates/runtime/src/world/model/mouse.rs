use std::collections::HashMap;

use glam::{Quat, Vec3};

use crate::input::{InputEvent, InputRecord};
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::WorldQueryFilter;
use crate::world::model::World;

pub const MOUSE_RAY_LENGTH: f32 = 280.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MouseState {
    pub x: f32,
    pub y: f32,
    pub view_x: f32,
    pub view_y: f32,
    pub icon: String,
    pub target_filter: Option<InstanceId>,
}

#[derive(Default)]
pub(crate) struct Mice {
    states: HashMap<i64, MouseState>,
}

impl World {
    pub fn mouse(&self, player: i64) -> MouseState {
        self.mice.states.get(&player).cloned().unwrap_or_default()
    }

    pub fn mouse_mut(&mut self, player: i64) -> &mut MouseState {
        self.mice.states.entry(player).or_default()
    }

    pub fn set_mouse_position(&mut self, player: i64, x: f32, y: f32, view_x: f32, view_y: f32) {
        let state = self.mouse_mut(player);
        let moved = state.x != x || state.y != y;
        state.x = x;
        state.y = y;
        state.view_x = view_x;
        state.view_y = view_y;
        if moved && self.local_player_id() == Some(player) {
            self.input.record(InputRecord::MouseMoved { x, y });
        }
    }

    #[doc(hidden)]
    pub fn note_mouse_input(&mut self, event: InputEvent) -> bool {
        if event.input_type != crate::enums::USER_INPUT_TYPE_MOUSE_MOVEMENT {
            return false;
        }
        let Some(player) = self.local_player_id() else {
            return false;
        };
        let state = self.mouse_mut(player);
        let moved = state.x != event.position.x || state.y != event.position.y;
        state.x = event.position.x;
        state.y = event.position.y;
        moved
    }

    pub fn mouse_ray(&self, mouse: &MouseState) -> (Vec3, Vec3) {
        let camera = self
            .instances()
            .find_first_child_of_class(self.world_root_id(), ClassId::Camera, false)
            .and_then(|id| self.node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::Camera(camera) => Some((
                    camera.position,
                    camera.rotation,
                    camera.field_of_view.clamp(1.0, 120.0),
                )),
                _ => None,
            });
        let Some((position, rotation, field_of_view)) = camera else {
            return (Vec3::ZERO, Vec3::NEG_Z * MOUSE_RAY_LENGTH);
        };
        if mouse.view_x <= 0.0 || mouse.view_y <= 0.0 {
            return (position, rotation * Vec3::NEG_Z * MOUSE_RAY_LENGTH);
        }
        let half_height = (field_of_view.to_radians() * 0.5).tan();
        let aspect = mouse.view_x / mouse.view_y;
        let ndc_x = (mouse.x / mouse.view_x) * 2.0 - 1.0;
        let ndc_y = 1.0 - (mouse.y / mouse.view_y) * 2.0;
        let direction = rotation
            * Vec3::new(ndc_x * half_height * aspect, ndc_y * half_height, -1.0).normalize();
        (position, direction * MOUSE_RAY_LENGTH)
    }

    pub fn mouse_hit(&self, player: i64, mouse: &MouseState) -> (Vec3, Option<InstanceId>, Vec3) {
        let (origin, direction) = self.mouse_ray(mouse);
        let filter = WorldQueryFilter {
            filter_descendants: [self.player_body(player), mouse.target_filter]
                .into_iter()
                .flatten()
                .collect(),
            ..Default::default()
        };
        match self.raycast(origin, direction, &filter) {
            Some(hit) => (hit.position, Some(hit.instance), hit.normal),
            None => (origin + direction, None, Vec3::Y),
        }
    }
}

pub fn look_rotation(direction: Vec3) -> Quat {
    let forward = direction.normalize_or_zero();
    if forward.length_squared() < 1.0e-6 {
        return Quat::IDENTITY;
    }
    let reference = if forward.y.abs() > 0.999 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let right = reference.cross(-forward).normalize_or_zero();
    if right.length_squared() < 1.0e-6 {
        return Quat::IDENTITY;
    }
    let up = (-forward).cross(right);
    Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward)).normalize()
}
