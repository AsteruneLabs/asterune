use glam::{EulerRot, Quat, Vec3};

use super::{Blend, STYLE_EASE_IN_OUT, Shot};
use crate::instance::InstanceComponent;
use crate::world::World;

const TURN_PER_PIXEL: f32 = 0.005;
const MOST_PITCH: f32 = 1.5;
const NEAREST: f32 = 0.5;
const FARTHEST: f32 = 400.0;
const AHEAD: f32 = 10.0;
const RELEASE_BLEND: f32 = 0.35;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    pivot: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    field_of_view: f32,
}

impl Held {
    fn shot(&self) -> Shot {
        let rotation = Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        Shot {
            position: self.pivot + rotation * Vec3::Z * self.distance,
            rotation,
            field_of_view: self.field_of_view,
        }
    }
}

impl World {
    fn current_camera_shot(&self) -> Option<Shot> {
        let camera = self.current_camera()?;
        match &self.node(camera)?.component {
            InstanceComponent::Camera(camera) => Some(Shot {
                position: camera.position,
                rotation: camera.rotation,
                field_of_view: camera.field_of_view,
            }),
            _ => None,
        }
    }

    fn held_view(&mut self) -> Option<&mut Held> {
        if self.camera_brain.held.is_none() {
            let shot = self.current_camera_shot()?;
            let forward = shot.rotation * -Vec3::Z;
            let pivot = self
                .live_rig_subject()
                .and_then(|subject| subject.position)
                .filter(|pivot| (*pivot - shot.position).dot(forward) > 0.1)
                .unwrap_or(shot.position + forward * AHEAD);
            let back = shot.position - pivot;
            let distance = back.length().clamp(NEAREST, FARTHEST);
            let direction = back.normalize_or(Vec3::Z);
            self.camera_brain.held = Some(Held {
                pivot,
                yaw: direction.x.atan2(direction.z),
                pitch: (-direction.y)
                    .clamp(-1.0, 1.0)
                    .asin()
                    .clamp(-MOST_PITCH, MOST_PITCH),
                distance,
                field_of_view: shot.field_of_view,
            });
        }
        self.camera_brain.held.as_mut()
    }

    fn write_held(&mut self) {
        let Some(shot) = self.camera_brain.held.map(|held| held.shot()) else {
            return;
        };
        let Some(camera) = self.current_camera() else {
            return;
        };
        if let Some(node) = self.instances_mut().get_mut(camera)
            && let InstanceComponent::Camera(camera) = &mut node.component
        {
            camera.position = shot.position;
            camera.rotation = shot.rotation;
        }
    }

    pub fn turn_held_camera(&mut self, dx: f32, dy: f32) {
        let Some(held) = self.held_view() else {
            return;
        };
        held.yaw -= dx * TURN_PER_PIXEL;
        held.pitch = (held.pitch - dy * TURN_PER_PIXEL).clamp(-MOST_PITCH, MOST_PITCH);
        self.write_held();
    }

    pub fn zoom_held_camera(&mut self, notches: f32) {
        let Some(held) = self.held_view() else {
            return;
        };
        held.distance = (held.distance * 0.85_f32.powf(notches)).clamp(NEAREST, FARTHEST);
        self.write_held();
    }

    pub fn camera_held(&self) -> bool {
        self.camera_brain.held.is_some()
    }

    pub fn release_held_camera(&mut self) {
        let Some(held) = self.camera_brain.held.take() else {
            return;
        };
        let from = held.shot();
        let view = &mut self.camera_brain.view;
        if view.live.is_some() {
            view.blend = Some(Blend {
                from,
                from_rig: None,
                elapsed: 0.0,
                duration: RELEASE_BLEND,
                style: STYLE_EASE_IN_OUT,
            });
        }
    }
}
