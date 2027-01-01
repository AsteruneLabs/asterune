use crate::baked_lighting::BakeOwner;
use crate::instance::object::ComponentKind;
use crate::instance::{ComponentClass, InstanceComponent, InstanceId};
use crate::world::{EventLog, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceSignal {
    InterpolationFinished,
    BakeCompleted(ComponentKind),
}

impl World {
    pub fn step_camera_interpolation(&mut self, dt: f32) {
        let cameras: Vec<InstanceId> = {
            let instances = self.instances();
            instances
                .component_ids(ComponentClass::Camera)
                .iter()
                .copied()
                .filter(|id| {
                    matches!(instances.get(*id).map(|node| &node.component),
                        Some(InstanceComponent::Camera(camera)) if camera.interpolation.is_some())
                })
                .collect()
        };
        for id in cameras {
            let Some(InstanceComponent::Camera(camera)) =
                self.node_mut(id).map(|node| &mut node.component)
            else {
                continue;
            };
            let Some(move_) = &mut camera.interpolation else {
                continue;
            };
            move_.elapsed += dt.max(0.0);
            let alpha = if move_.duration <= f32::EPSILON {
                1.0
            } else {
                (move_.elapsed / move_.duration).clamp(0.0, 1.0)
            };
            let eased = alpha * alpha * (3.0 - 2.0 * alpha);
            let move_ = *move_;
            camera.position = move_.start_position.lerp(move_.end_position, eased);
            camera.rotation = move_
                .start_rotation
                .slerp(move_.end_rotation, eased)
                .normalize();
            camera.focus_position = move_
                .start_focus_position
                .lerp(move_.end_focus_position, eased);
            camera.focus_rotation = move_
                .start_focus_rotation
                .slerp(move_.end_focus_rotation, eased)
                .normalize();
            let finished = alpha >= 1.0;
            if finished {
                camera.interpolation = None;
            }
            self.instances_mut().notify_changed(id, "Transform");
            if finished {
                self.instance_signals
                    .push((id, InstanceSignal::InterpolationFinished));
            }
        }
    }

    pub fn note_bake_completed(&mut self, (id, kind): BakeOwner) {
        self.instance_signals
            .push((id, InstanceSignal::BakeCompleted(kind)));
    }

    pub fn instance_signals(&self) -> &EventLog<(InstanceId, InstanceSignal)> {
        &self.instance_signals
    }
}
