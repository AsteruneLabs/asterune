use glam::{Quat, Vec3};

use crate::instance::InstanceComponent;
use crate::world::World;

#[derive(Clone, Copy, Debug)]
pub struct InputsHasher(u64);

impl Default for InputsHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl InputsHasher {
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        }
        self
    }

    pub fn u64(&mut self, value: u64) -> &mut Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn number(&mut self, value: f32) -> &mut Self {
        let quantised = if value.is_finite() {
            (f64::from(value) * 1000.0).round() as i64
        } else {
            i64::MIN
        };
        self.u64(quantised as u64)
    }

    pub fn numbers(&mut self, values: &[f32]) -> &mut Self {
        for value in values {
            self.number(*value);
        }
        self
    }

    pub fn text(&mut self, value: &str) -> &mut Self {
        self.u64(value.len() as u64).bytes(value.as_bytes())
    }

    pub fn finish(&self) -> u64 {
        self.0.max(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeInputs {
    pub kind: u8,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub settings: Vec<f32>,
}

pub fn reach(size: Vec3) -> f32 {
    (size.max_element() * 0.5).clamp(16.0, 256.0)
}

fn box_bounds(position: Vec3, rotation: Quat, size: Vec3) -> (Vec3, Vec3) {
    let half = size * 0.5;
    let axes = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z];
    let extent = axes[0].abs() * half.x + axes[1].abs() * half.y + axes[2].abs() * half.z;
    (position - extent, position + extent)
}

fn overlaps((a_min, a_max): (Vec3, Vec3), (b_min, b_max): (Vec3, Vec3)) -> bool {
    a_min.cmple(b_max).all() && b_min.cmple(a_max).all()
}

impl BakeInputs {
    pub fn hash(&self, world: &World) -> u64 {
        let reach = reach(self.size);
        let (min, max) = box_bounds(self.position, self.rotation, self.size);
        let region = (min - Vec3::splat(reach), max + Vec3::splat(reach));
        let mut hasher = InputsHasher::default();
        hasher.bytes(&[self.kind]);
        hasher.numbers(&self.position.to_array());
        hasher.numbers(&self.rotation.normalize().to_array());
        hasher.numbers(&self.size.to_array());
        hasher.numbers(&self.settings);
        lighting(&mut hasher, &world.lighting);
        let mut parts: Vec<u64> = world
            .objects()
            .filter_map(|(id, object)| {
                let geometry = object.geometry.as_ref()?;
                let renderable = object
                    .renderable
                    .as_ref()
                    .filter(|r| r.transparency < 0.999)?;
                let pose = world.world_pose(id)?;
                overlaps(
                    box_bounds(pose.position, pose.rotation, geometry.size),
                    region,
                )
                .then_some((pose, geometry, renderable))
            })
            .map(|(pose, geometry, renderable)| {
                let mut part_hash = InputsHasher::default();
                part_hash
                    .u64(geometry.collision_key())
                    .bytes(&[renderable.material])
                    .numbers(&pose.position.to_array())
                    .numbers(&pose.rotation.normalize().to_array())
                    .numbers(&renderable.color)
                    .number(renderable.transparency)
                    .number(renderable.reflectance)
                    .bytes(&[u8::from(renderable.cast_shadow), renderable.render_layer])
                    .text(renderable.material_asset())
                    .text(renderable.material_variant())
                    .text(renderable.texture());
                if let Some(mesh) = geometry.source.mesh() {
                    part_hash.u64(mesh.baked().key);
                }
                part_hash.finish()
            })
            .collect();
        parts.sort_unstable();
        hasher.u64(parts.len() as u64);
        for part in parts {
            hasher.u64(part);
        }
        let arena = world.instances();
        let mut lights: Vec<u64> = world
            .visual_effects()
            .filter_map(|node| {
                let InstanceComponent::Light(light) = &node.component else {
                    return None;
                };
                if !light.enabled {
                    return None;
                }
                let anchor = node.parent.and_then(|parent| {
                    world
                        .object(parent)
                        .zip(world.world_pose(parent))
                        .map(|(object, pose)| (pose.position, pose.rotation, object.size()))
                        .or_else(|| {
                            crate::instance::placement::world_placement(arena, parent)
                                .map(|placed| (placed.position, placed.rotation, Vec3::ZERO))
                        })
                })?;
                let range = light.range.max(0.0) + anchor.2.length() * 0.5;
                let near = (anchor.0.clamp(region.0, region.1) - anchor.0).length() <= range;
                if !near {
                    return None;
                }
                let scenario = world
                    .lighting_scenario_of(node.id)
                    .and_then(|id| world.node(id))
                    .map_or("", |scenario| scenario.name.as_str());
                let mut light_hash = InputsHasher::default();
                light_hash
                    .text(&format!("{:?}{light:?}", node.class))
                    .text(scenario)
                    .numbers(&anchor.0.to_array())
                    .numbers(&anchor.1.normalize().to_array())
                    .numbers(&anchor.2.to_array());
                Some(light_hash.finish())
            })
            .collect();
        lights.sort_unstable();
        hasher.u64(lights.len() as u64);
        for light in lights {
            hasher.u64(light);
        }
        if let Some(terrain) = world.terrain() {
            terrain_tiles(&mut hasher, &terrain.field, region);
        }
        hasher.finish()
    }
}

fn lighting(hasher: &mut InputsHasher, lighting: &crate::world::Lighting) {
    hasher
        .number(lighting.brightness)
        .numbers(&lighting.ambient)
        .numbers(&lighting.outdoor_ambient)
        .number(lighting.clock_time)
        .number(lighting.geographic_latitude)
        .bytes(&[u8::from(lighting.global_shadows), lighting.style])
        .numbers(&lighting.color_shift_top)
        .numbers(&lighting.color_shift_bottom)
        .number(lighting.exposure_compensation)
        .number(lighting.environment_diffuse_scale)
        .number(lighting.environment_specular_scale)
        .number(lighting.ambient_brightness);
}

fn terrain_tiles(
    hasher: &mut InputsHasher,
    field: &crate::instance::terrain::TerrainField,
    (min, max): (Vec3, Vec3),
) {
    let keys: Vec<_> = field
        .keys()
        .filter(|key| overlaps(key.bounds(), (min, max)))
        .collect();
    hasher.u64(keys.len() as u64);
    if !keys.is_empty() {
        hasher.bytes(&field.encode_tiles(&keys));
    }
    let mut features: Vec<u64> = field
        .features()
        .iter()
        .filter(|feature| overlaps(feature.bounds(), (min, max)))
        .map(|feature| {
            let mut hash = InputsHasher::default();
            hash.text(&format!("{:?}", feature.kind))
                .bytes(&[feature.material])
                .u64(feature.order as u64);
            hash.finish()
        })
        .collect();
    features.sort_unstable();
    for feature in features {
        hasher.u64(feature);
    }
}
