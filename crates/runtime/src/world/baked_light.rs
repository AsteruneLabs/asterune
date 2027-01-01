use std::sync::Arc;

use glam::Vec3;

use crate::baked_lighting::{self, BakeOwner, GridFrame, ProbeGridOrCube, ScenarioWeights};
use crate::instance::object::{ComponentKind, LightProbeVolume};
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::World;

#[derive(Clone, Debug, PartialEq)]
pub struct LightingScenarioState {
    pub id: InstanceId,
    pub name: String,
    pub target: f32,
    pub fade_time: f32,
}

impl World {
    pub fn lighting_scenario_of(&self, id: InstanceId) -> Option<InstanceId> {
        let root = self.world_root_id();
        let mut at = self.node(id)?.parent;
        while let Some(current) = at {
            if current == root {
                return None;
            }
            let node = self.node(current)?;
            if matches!(node.component, InstanceComponent::LightingScenario(_)) {
                return Some(current);
            }
            at = node.parent;
        }
        None
    }

    pub fn lighting_scenarios(&self) -> Vec<LightingScenarioState> {
        let root = self.world_root_id();
        self.visual_effects()
            .filter_map(|node| {
                let InstanceComponent::LightingScenario(scenario) = &node.component else {
                    return None;
                };
                if !self.instances().is_descendant_of(node.id, root) {
                    return None;
                }
                Some(LightingScenarioState {
                    id: node.id,
                    name: node.name.clone(),
                    target: scenario.target_weight(),
                    fade_time: scenario.fade_time.max(0.0),
                })
            })
            .collect()
    }

    pub fn scenario_target_weights(&self) -> ScenarioWeights {
        ScenarioWeights::new(
            self.lighting_scenarios()
                .into_iter()
                .map(|scenario| (scenario.name, scenario.target)),
        )
    }

    pub fn set_runtime_bake(&mut self, id: InstanceId, bake: Arc<ProbeGridOrCube>) {
        self.runtime_bakes.insert((id, bake.component()), bake);
    }

    pub fn runtime_bake(&self, owner: BakeOwner) -> Option<&Arc<ProbeGridOrCube>> {
        self.runtime_bakes.get(&owner)
    }

    pub fn set_bake_state(&mut self, (id, kind): BakeOwner, state: u8) -> bool {
        let held = self.object(id).and_then(|object| match kind {
            ComponentKind::LightProbeVolume => Some(object.light_probe_volume()?.bake_state),
            ComponentKind::ReflectionProbe => Some(object.reflection_probe()?.bake_state),
            _ => None,
        });
        if held.is_none_or(|held| held == state) {
            return false;
        }
        self.instances_mut().edit_builtin(id, kind, |object| {
            if kind == ComponentKind::ReflectionProbe {
                if let Some(probe) = object.reflection_probe_mut() {
                    probe.bake_state = state;
                }
            } else if let Some(volume) = object.light_probe_volume_mut() {
                volume.bake_state = state;
            }
        });
        true
    }

    pub fn indirect_light(&self, position: Vec3, normal: Vec3) -> Option<Vec3> {
        let weights = self.scenario_target_weights();
        let mut best: Option<(i32, f32, f32, Vec3, f32)> = None;
        let mut blended = Vec3::ZERO;
        let mut sky = 0.0;
        let mut total = 0.0;
        for (id, object, region) in self.instances().regions(ComponentKind::LightProbeVolume) {
            let Some(volume) = object.light_probe_volume().filter(|volume| volume.enabled) else {
                continue;
            };
            let region = region.at_least(LightProbeVolume::MIN_SIZE);
            let bake = self
                .runtime_bake((id, ComponentKind::LightProbeVolume))
                .cloned()
                .or_else(|| baked_lighting::load(&volume.baked_lighting));
            let Some(grid) = bake.as_deref().and_then(ProbeGridOrCube::as_grid) else {
                continue;
            };
            if grid.resolution != volume.resolution(region.size) {
                continue;
            }
            let frame = GridFrame {
                position: region.position,
                rotation: region.rotation,
                size: region.size,
                blend_distance: volume.blend_distance.max(0.0),
                normal_bias: volume.normal_bias,
            };
            let Some(sample) = grid.sample_with(&frame, position, normal, &weights) else {
                continue;
            };
            let light = sample.light * volume.intensity.clamp(0.0, 16.0);
            let sky_share = if volume.sky_occlusion {
                sample.sky
            } else {
                0.0
            };
            let volume_size = region.size.element_product();
            if sample.weight >= 1.0 {
                let better = best.is_none_or(|(priority, smallest, ..)| {
                    volume.priority > priority
                        || (volume.priority == priority && volume_size < smallest)
                });
                if better {
                    best = Some((volume.priority, volume_size, 1.0, light, sky_share));
                }
            }
            blended += light * sample.weight;
            sky += sky_share * sample.weight;
            total += sample.weight;
        }
        let (light, sky, weight) = match best {
            Some((_, _, weight, light, sky)) => (light, sky, weight),
            None if total > 0.0 => (blended / total, sky / total, total.min(1.0)),
            None => return None,
        };
        let lighting = &self.lighting;
        let outdoor = Vec3::from_array(lighting.outdoor_ambient);
        let indoor = Vec3::from_array(lighting.ambient);
        let lit = light + outdoor * sky + indoor * (1.0 - sky);
        Some(lit * weight + outdoor * (1.0 - weight))
    }
}
