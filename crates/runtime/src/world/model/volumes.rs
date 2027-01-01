use std::sync::Arc;

use crate::instance::object::{ComponentKind, Host, Volume};
use crate::instance::{
    AtmosphereComponent, ComponentClass, InstanceId, PostEffectComponent, Region,
};
use crate::world::model::World;
use crate::world::model::parallel::{read, write};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvironmentBlend {
    pub post_effects: Vec<PostEffectComponent>,
    pub atmosphere: Option<AtmosphereComponent>,
    pub reverb: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BlendKey {
    revisions: [u64; 3],
    /// The camera's own post effects (the camera moves every frame, so its
    /// class's revision would never hold still).
    camera: Vec<PostEffectComponent>,
    environment: Option<InstanceId>,
    influences: Vec<(InstanceId, u16)>,
}

#[derive(Default)]
pub(crate) struct BlendCache {
    entry: Option<(BlendKey, Arc<EnvironmentBlend>)>,
}

fn lerp_json(below: &serde_json::Value, above: &serde_json::Value, t: f64) -> serde_json::Value {
    use serde_json::Value;
    match (below, above) {
        (Value::Number(a), Value::Number(b)) => {
            let (Some(a), Some(b)) = (a.as_f64(), b.as_f64()) else {
                return above.clone();
            };
            if b.fract() == 0.0 && a.fract() == 0.0 && (above.is_u64() || above.is_i64()) {
                return if t >= 0.5 {
                    above.clone()
                } else {
                    below.clone()
                };
            }
            serde_json::Number::from_f64(a + (b - a) * t).map_or(above.clone(), Value::Number)
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            Value::Array(a.iter().zip(b).map(|(a, b)| lerp_json(a, b, t)).collect())
        }
        (Value::Object(a), Value::Object(b)) => Value::Object(
            b.iter()
                .map(|(key, value)| {
                    let blended = a
                        .get(key)
                        .map_or(value.clone(), |old| lerp_json(old, value, t));
                    (key.clone(), blended)
                })
                .collect(),
        ),
        _ if t >= 0.5 => above.clone(),
        _ => below.clone(),
    }
}

fn lerp<T: serde::Serialize + serde::de::DeserializeOwned + Clone>(
    below: &T,
    above: &T,
    t: f32,
) -> T {
    if t >= 1.0 {
        return above.clone();
    }
    if t <= 0.0 {
        return below.clone();
    }
    let (Ok(a), Ok(b)) = (serde_json::to_value(below), serde_json::to_value(above)) else {
        return above.clone();
    };
    serde_json::from_value(lerp_json(&a, &b, f64::from(t))).unwrap_or_else(|_| above.clone())
}

impl Volume {
    pub fn influence(&self, region: Region, point: glam::Vec3) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let weight = self.weight.clamp(0.0, 1.0);
        if self.global {
            return weight;
        }
        let local = region.local(point);
        let half = (region.size * 0.5).max(glam::Vec3::splat(1e-3));
        let outside = if self.shape == 1 {
            let length = (local / half).length();
            if length <= 1.0 {
                0.0
            } else {
                (local - local / length).length()
            }
        } else {
            (local.abs() - half).max(glam::Vec3::ZERO).length()
        };
        if outside <= 0.0 {
            weight
        } else if self.blend_distance <= 0.0 || outside >= self.blend_distance {
            0.0
        } else {
            weight * (1.0 - outside / self.blend_distance)
        }
    }
}

fn volumes_revision(instances: &crate::instance::InstanceArena) -> u64 {
    ComponentKind::ALL
        .into_iter()
        .filter(|kind| *kind == ComponentKind::Volume || kind.info().lives_on(Host::Volume))
        .map(|kind| instances.builtin_revision(kind))
        .max()
        .unwrap_or(0)
}

impl World {
    pub fn volumes_at(&self, point: glam::Vec3) -> Vec<(InstanceId, f32)> {
        let mut found: Vec<(i32, InstanceId, f32)> = self
            .instances()
            .regions(ComponentKind::Volume)
            .filter_map(|(id, object, region)| {
                let volume = object.volume()?;
                let influence = volume.influence(region, point);
                (influence > 0.0).then_some((volume.priority, id, influence))
            })
            .collect();
        found.sort_by_key(|(priority, id, _)| (*priority, *id));
        found
            .into_iter()
            .map(|(_, id, influence)| (id, influence))
            .collect()
    }

    pub fn environment_blend(&self) -> Arc<EnvironmentBlend> {
        let camera = self.current_camera();
        let instances = self.instances();
        let at = camera
            .and_then(|id| instances.component::<crate::instance::CameraComponent>(id))
            .map_or(glam::Vec3::ZERO, |camera| camera.position);
        let influences: Vec<(InstanceId, f32)> = self.volumes_at(at);
        let key = BlendKey {
            revisions: [
                instances.class_revision(ComponentClass::Environment),
                volumes_revision(instances),
                instances.topology_revision(),
            ],
            camera: camera
                .and_then(|id| instances.environment_components(id))
                .map(|view| view.post_effects().cloned().collect())
                .unwrap_or_default(),
            environment: self.environment_id(),
            influences: influences
                .iter()
                .map(|&(id, influence)| (id, (influence * 1000.0).round() as u16))
                .collect(),
        };
        if let Some((held, blend)) = &read(&self.environment_blend).entry
            && *held == key
        {
            return Arc::clone(blend);
        }
        let blend = Arc::new(self.blend(camera, &influences));
        write(&self.environment_blend).entry = Some((key, Arc::clone(&blend)));
        blend
    }

    fn blend(
        &self,
        camera: Option<InstanceId>,
        influences: &[(InstanceId, f32)],
    ) -> EnvironmentBlend {
        let instances = self.instances();
        let mut post: Vec<PostEffectComponent> = self
            .environment_components()
            .map(|components| components.post_effects().cloned().collect())
            .unwrap_or_default();
        let mut atmosphere = self.source_atmosphere().cloned();
        let mut reverb: Option<(f32, u8)> = None;
        for &(id, influence) in influences {
            let Some((volume, carried)) = instances
                .object(id)
                .and_then(|object| Some((object.volume()?, object.environment()?)))
            else {
                continue;
            };
            for effect in carried.post_effects() {
                let kind = effect.kind();
                match post.iter_mut().find(|held| held.kind() == kind) {
                    Some(held) => *held = lerp(held, effect, influence),
                    None => {
                        let below =
                            PostEffectComponent::default_of(kind).unwrap_or_else(|| effect.clone());
                        post.push(lerp(&below, effect, influence));
                    }
                }
            }
            if let Some(air) = carried.atmosphere() {
                let below = atmosphere.unwrap_or_default();
                atmosphere = Some(lerp(&below, air, influence));
            }
            if volume.reverb != 0 && reverb.is_none_or(|(held, _)| influence >= held) {
                reverb = Some((influence, volume.reverb));
            }
        }
        if let Some(view) = camera.and_then(|id| instances.environment_components(id)) {
            for effect in view.post_effects() {
                match post.iter_mut().find(|held| held.kind() == effect.kind()) {
                    Some(held) => *held = effect.clone(),
                    None => post.push(effect.clone()),
                }
            }
        }
        post.sort_by_key(|effect| effect.kind().index());
        EnvironmentBlend {
            post_effects: post,
            atmosphere,
            reverb: reverb.map(|(_, reverb)| reverb),
        }
    }

    fn source_atmosphere(&self) -> Option<&AtmosphereComponent> {
        self.instances()
            .environment_components(self.environment_source(ComponentKind::Atmosphere)?)?
            .atmosphere()
    }
}
