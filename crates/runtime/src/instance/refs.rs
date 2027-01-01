use super::{ConstraintComponent, InstanceComponent, InstanceId};
use crate::gui::GuiLayoutKind;

pub fn visit_instance_refs(
    component: &mut InstanceComponent,
    mut visit: impl FnMut(&mut InstanceId),
) {
    remap_instance_refs(component, |mut id| {
        visit(&mut id);
        Some(id)
    });
}

pub fn remap_instance_refs(
    component: &mut InstanceComponent,
    mut map: impl FnMut(InstanceId) -> Option<InstanceId>,
) {
    let map = &mut map;
    let mut one = |slot: &mut Option<InstanceId>| {
        if let Some(id) = *slot {
            *slot = map(id);
        }
    };
    match component {
        InstanceComponent::Joint(joint) => {
            one(&mut joint.object0);
            one(&mut joint.object1);
        }
        InstanceComponent::RigControl(control) => {
            one(&mut control.chain_root);
            one(&mut control.end_effector);
            one(&mut control.target);
            one(&mut control.pole);
            one(&mut control.left_foot);
            one(&mut control.right_foot);
        }
        InstanceComponent::PartLink(link) => {
            one(&mut link.object0);
            one(&mut link.object1);
        }
        InstanceComponent::Constraint(ConstraintComponent { base, .. }) => {
            one(&mut base.attachment0);
            one(&mut base.attachment1);
        }
        InstanceComponent::Beam(beam) => {
            one(&mut beam.attachment0);
            one(&mut beam.attachment1);
            one(&mut beam.curve);
        }
        InstanceComponent::Trail(trail) => {
            one(&mut trail.attachment0);
            one(&mut trail.attachment1);
        }
        InstanceComponent::Particle(particle) => {
            one(&mut particle.sub_emitter);
            one(&mut particle.shader);
        }
        InstanceComponent::MaterialVariant(variant) => one(&mut variant.shader),
        InstanceComponent::Animation(animation) => one(&mut animation.clip),
        InstanceComponent::Object(object) => {
            if let Some(controller) = object.movement_mut() {
                one(&mut controller.root);
            }
            if let Some(rig) = object.animator_mut() {
                one(&mut rig.skeleton_root);
            }
        }
        InstanceComponent::Pathfinding(link) => {
            one(&mut link.attachment0);
            one(&mut link.attachment1);
        }
        InstanceComponent::Sound(sound) => one(&mut sound.sound_group),
        InstanceComponent::SoundGroup(group) => {
            one(&mut group.send_to);
            one(&mut group.ducked_by);
        }
        InstanceComponent::GuiObject(gui) => {
            one(&mut gui.focus.ring);
            one(&mut gui.focus.active_descendant);
            for slot in gui.focus.next.iter_mut().flat_map(|next| next.iter_mut()) {
                one(slot);
            }
            if let Some(effect) = gui.components.get_mut(GuiLayoutKind::Effect) {
                one(&mut effect.effect.shader);
            }
        }
        InstanceComponent::GuiLayer(layer) => {
            if let Some(effect) = layer.components.get_mut(GuiLayoutKind::Effect) {
                one(&mut effect.effect.shader);
            }
        }
        _ => {}
    }
}
