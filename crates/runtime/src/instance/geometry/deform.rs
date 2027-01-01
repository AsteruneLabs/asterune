use std::sync::Arc;

use asterune_geometry::RenderVertex;
use glam::{Mat4, Quat, Vec3};

pub const MAX_BONES: usize = 128;
pub const MAX_MORPHS: usize = 64;
pub const BONES_PER_VERTEX: usize = 4;
pub const NO_BONE: u8 = u8::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct SkinBone {
    pub name: String,
    pub rest_position: Vec3,
    pub rest_rotation: Quat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MorphTarget {
    pub name: String,
    pub deltas: Vec<Vec3>,
    pub weight: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshDeformation {
    pub bones: Vec<SkinBone>,
    pub weights: Vec<[(u8, f32); BONES_PER_VERTEX]>,
    pub morphs: Vec<MorphTarget>,
}

impl MeshDeformation {
    pub fn scale_lengths(&mut self, factor: f32) {
        for bone in &mut self.bones {
            bone.rest_position *= factor;
        }
        for morph in &mut self.morphs {
            for delta in &mut morph.deltas {
                *delta *= factor;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bones.is_empty() && self.morphs.is_empty()
    }

    pub fn is_active(&self) -> bool {
        !self.bones.is_empty() || self.morphs.iter().any(|morph| morph.weight != 0.0)
    }

    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|bone| bone.name == name)
    }

    pub fn morph_mut(&mut self, name: &str) -> Option<&mut MorphTarget> {
        self.morphs.iter_mut().find(|morph| morph.name == name)
    }

    pub fn set_vertex_weights(&mut self, slot: usize, weights: &[(u8, f32)]) {
        let mut kept: Vec<(u8, f32)> = weights
            .iter()
            .copied()
            .filter(|(bone, weight)| {
                usize::from(*bone) < self.bones.len() && weight.is_finite() && *weight > 0.0
            })
            .collect();
        kept.sort_by(|a, b| b.1.total_cmp(&a.1));
        kept.truncate(BONES_PER_VERTEX);
        let total: f64 = kept.iter().map(|(_, weight)| f64::from(*weight)).sum();
        let mut row = [(NO_BONE, 0.0); BONES_PER_VERTEX];
        if total > 0.0 {
            for (slot, (bone, weight)) in row.iter_mut().zip(kept) {
                *slot = (bone, (f64::from(weight) / total) as f32);
            }
        }
        if self.weights.len() <= slot {
            self.weights
                .resize(slot + 1, [(NO_BONE, 0.0); BONES_PER_VERTEX]);
        }
        self.weights[slot] = row;
    }

    pub fn vertex_weights(&self, slot: usize) -> Vec<(u8, f32)> {
        self.weights
            .get(slot)
            .map(|row| {
                row.iter()
                    .copied()
                    .filter(|(bone, _)| *bone != NO_BONE)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn auto_weight(&mut self, positions: &[Vec3], scale: Vec3) {
        if self.bones.is_empty() {
            return;
        }
        for (slot, position) in positions.iter().enumerate() {
            let at = *position * scale;
            let mut nearest: Vec<(u8, f32)> = self
                .bones
                .iter()
                .enumerate()
                .map(|(index, bone)| (index as u8, at.distance_squared(bone.rest_position)))
                .collect();
            nearest.sort_by(|a, b| a.1.total_cmp(&b.1));
            nearest.truncate(2);
            let weights: Vec<(u8, f32)> = nearest
                .into_iter()
                .map(|(bone, distance)| (bone, 1.0 / distance.max(1e-4)))
                .collect();
            self.set_vertex_weights(slot, &weights);
        }
    }

    pub fn skin_matrices(&self, pose: impl Fn(&str) -> Option<(Vec3, Quat)>) -> Vec<Mat4> {
        self.skin_matrices_by_index(|index| pose(&self.bones[index].name))
    }

    pub fn skin_matrices_by_index(
        &self,
        pose: impl Fn(usize) -> Option<(Vec3, Quat)>,
    ) -> Vec<Mat4> {
        self.scaled_skin_matrices_by_index(|index| {
            pose(index).map(|(position, rotation)| (position, rotation, Vec3::ONE))
        })
    }

    pub fn scaled_skin_matrices(
        &self,
        pose: impl Fn(&str) -> Option<(Vec3, Quat, Vec3)>,
    ) -> Vec<Mat4> {
        self.scaled_skin_matrices_by_index(|index| pose(&self.bones[index].name))
    }

    pub fn scaled_skin_matrices_by_index(
        &self,
        pose: impl Fn(usize) -> Option<(Vec3, Quat, Vec3)>,
    ) -> Vec<Mat4> {
        self.bones
            .iter()
            .enumerate()
            .map(|(index, bone)| match pose(index) {
                Some((position, rotation, scale)) => {
                    Mat4::from_scale_rotation_translation(scale, rotation, position)
                        * Mat4::from_rotation_translation(bone.rest_rotation, bone.rest_position)
                            .inverse()
                }
                None => Mat4::IDENTITY,
            })
            .collect()
    }

    pub fn deform_point(&self, slot: usize, position: Vec3, scale: Vec3, skin: &[Mat4]) -> Vec3 {
        let mut position = position;
        for morph in &self.morphs {
            if morph.weight != 0.0
                && let Some(delta) = morph.deltas.get(slot)
            {
                position += *delta * morph.weight;
            }
        }
        let Some(row) = self.weights.get(slot).filter(|row| row[0].0 != NO_BONE) else {
            return position;
        };
        let at = position * scale;
        let mut sum = Vec3::ZERO;
        for (bone, weight) in row {
            if let Some(matrix) = skin.get(usize::from(*bone)) {
                sum += matrix.transform_point3(at) * *weight;
            }
        }
        sum / scale
    }

    fn deform_normal(&self, slot: usize, normal: Vec3, scale: Vec3, skin: &[Mat4]) -> Vec3 {
        let Some(row) = self.weights.get(slot).filter(|row| row[0].0 != NO_BONE) else {
            return normal;
        };
        let in_part = (normal / scale).normalize_or_zero();
        let mut sum = Vec3::ZERO;
        for (bone, weight) in row {
            if let Some(matrix) = skin.get(usize::from(*bone)) {
                sum += matrix.transform_vector3(in_part) * *weight;
            }
        }
        (sum * scale).normalize_or(normal)
    }

    pub fn deform(
        &self,
        baked: &asterune_geometry::BakedGeometry,
        scale: Vec3,
        skin: &[Mat4],
    ) -> Vec<RenderVertex> {
        let scale = scale.max(Vec3::splat(1e-6));
        baked
            .vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| {
                let Some(slot) = baked.sources.get(index).map(|slot| *slot as usize) else {
                    return *vertex;
                };
                let position =
                    self.deform_point(slot, Vec3::from_array(vertex.position), scale, skin);
                let normal = self.deform_normal(slot, Vec3::from_array(vertex.normal), scale, skin);
                RenderVertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    uv: vertex.uv,
                    uv2: vertex.uv2,
                    color: vertex.color,
                }
            })
            .collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"AMD1");
        let push_f32 = |out: &mut Vec<u8>, value: f32| out.extend_from_slice(&value.to_le_bytes());
        let push_name = |out: &mut Vec<u8>, name: &str| {
            let bytes = &name.as_bytes()[..name.len().min(u16::MAX as usize)];
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
        };
        out.extend_from_slice(&(self.bones.len() as u32).to_le_bytes());
        for bone in &self.bones {
            push_name(&mut out, &bone.name);
            for value in bone
                .rest_position
                .to_array()
                .into_iter()
                .chain(bone.rest_rotation.to_array())
            {
                push_f32(&mut out, value);
            }
        }
        out.extend_from_slice(&(self.weights.len() as u32).to_le_bytes());
        for row in &self.weights {
            for (bone, weight) in row {
                out.push(*bone);
                push_f32(&mut out, *weight);
            }
        }
        out.extend_from_slice(&(self.morphs.len() as u32).to_le_bytes());
        for morph in &self.morphs {
            push_name(&mut out, &morph.name);
            push_f32(&mut out, morph.weight);
            out.extend_from_slice(&(morph.deltas.len() as u32).to_le_bytes());
            for delta in &morph.deltas {
                for value in delta.to_array() {
                    push_f32(&mut out, value);
                }
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        struct Reader<'a>(&'a [u8]);
        impl Reader<'_> {
            fn take(&mut self, count: usize) -> Option<&[u8]> {
                if self.0.len() < count {
                    return None;
                }
                let (head, rest) = self.0.split_at(count);
                self.0 = rest;
                Some(head)
            }
            fn u32(&mut self) -> Option<u32> {
                self.take(4)
                    .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
            }
            fn f32(&mut self) -> Option<f32> {
                let value = self
                    .take(4)
                    .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))?;
                Some(if value.is_finite() { value } else { 0.0 })
            }
            fn name(&mut self) -> Option<String> {
                let length = self
                    .take(2)
                    .map(|bytes| u16::from_le_bytes(bytes.try_into().unwrap()))?;
                String::from_utf8(self.take(usize::from(length))?.to_vec()).ok()
            }
            fn count(&mut self, size: usize, limit: usize) -> Option<usize> {
                let count = self.u32()? as usize;
                (count <= limit && count.saturating_mul(size) <= self.0.len()).then_some(count)
            }
        }
        let mut reader = Reader(bytes);
        if reader.take(4)? != b"AMD1" {
            return None;
        }
        let mut deformation = Self::default();
        for _ in 0..reader.count(30, MAX_BONES)? {
            let name = reader.name()?;
            let position = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
            let rotation =
                Quat::from_xyzw(reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?);
            let length_squared = rotation.length_squared();
            let rotation = if length_squared.is_finite() && length_squared > 1e-6 {
                rotation.normalize()
            } else {
                Quat::IDENTITY
            };
            deformation.bones.push(SkinBone {
                name,
                rest_position: position,
                rest_rotation: rotation,
            });
        }
        for _ in 0..reader.count(20, usize::MAX)? {
            let mut row = [(NO_BONE, 0.0); BONES_PER_VERTEX];
            for slot in &mut row {
                let bone = reader.take(1)?[0];
                let weight = reader.f32()?;
                *slot = if usize::from(bone) < deformation.bones.len() {
                    (bone, weight)
                } else {
                    (NO_BONE, 0.0)
                };
            }
            deformation.set_vertex_weights(deformation.weights.len(), &row);
        }
        for _ in 0..reader.count(10, MAX_MORPHS)? {
            let name = reader.name()?;
            let weight = reader.f32()?;
            let mut deltas = Vec::new();
            for _ in 0..reader.count(12, usize::MAX)? {
                deltas.push(Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?));
            }
            deformation.morphs.push(MorphTarget {
                name,
                deltas,
                weight,
            });
        }
        Some(deformation)
    }
}

#[derive(Debug)]
pub struct SkinBinding {
    pub key: u64,
    pub bones: Vec<u32>,
    pub weights: Vec<[f32; 4]>,
    pub reach: Vec<Option<(Vec3, f32)>>,
    pub rigid: Option<(Vec3, f32)>,
    pub names: std::collections::HashMap<String, usize>,
    pub named: Vec<usize>,
}

impl SkinBinding {
    pub fn new(deformation: &MeshDeformation, baked: &asterune_geometry::BakedGeometry) -> Self {
        static KEYS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let count = baked.vertices.len();
        let mut bones = Vec::with_capacity(count);
        let mut weights = Vec::with_capacity(count);
        let mut members: Vec<Vec<Vec3>> = vec![Vec::new(); deformation.bones.len()];
        let mut rigid = Vec::new();
        for (index, vertex) in baked.vertices.iter().enumerate() {
            let position = Vec3::from_array(vertex.position);
            let row = baked
                .sources
                .get(index)
                .and_then(|slot| deformation.weights.get(*slot as usize))
                .filter(|row| row[0].0 != NO_BONE);
            let Some(row) = row else {
                bones.push(u32::MAX);
                weights.push([0.0; 4]);
                rigid.push(position);
                continue;
            };
            let mut packed = 0u32;
            let mut weight = [0.0; 4];
            for (lane, (bone, value)) in row.iter().enumerate() {
                let used = *bone != NO_BONE && usize::from(*bone) < members.len();
                packed |= u32::from(if used { *bone } else { NO_BONE }) << (lane * 8);
                if used {
                    weight[lane] = *value;
                    members[usize::from(*bone)].push(position);
                }
            }
            bones.push(packed);
            weights.push(weight);
        }
        let sphere = |points: &[Vec3]| -> Option<(Vec3, f32)> {
            let first = *points.first()?;
            let (min, max) = points.iter().fold((first, first), |(min, max), point| {
                (min.min(*point), max.max(*point))
            });
            let center = (min + max) * 0.5;
            let radius = points
                .iter()
                .map(|point| point.distance_squared(center))
                .fold(0.0_f32, f32::max)
                .sqrt();
            Some((center, radius))
        };
        let names: std::collections::HashMap<String, usize> = deformation
            .bones
            .iter()
            .enumerate()
            .rev()
            .map(|(index, bone)| (bone.name.clone(), index))
            .collect();
        Self {
            key: KEYS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            named: deformation
                .bones
                .iter()
                .map(|bone| names[&bone.name])
                .collect(),
            names,
            bones,
            weights,
            reach: members.iter().map(|points| sphere(points)).collect(),
            rigid: sphere(&rigid),
        }
    }

    pub fn bounds(&self, skin: &[Mat4], scale: Vec3) -> (Vec3, f32) {
        let scale = scale.max(Vec3::splat(1e-6));
        let (widest, narrowest) = (scale.max_element(), scale.min_element());
        let mut spheres: Vec<(Vec3, f32)> = Vec::with_capacity(self.reach.len() + 1);
        for (bone, reach) in self.reach.iter().enumerate() {
            if let (Some((center, radius)), Some(matrix)) = (reach, skin.get(bone)) {
                spheres.push((
                    matrix.transform_point3(*center * scale) / scale,
                    *radius * widest / narrowest,
                ));
            }
        }
        spheres.extend(self.rigid);
        let Some(first) = spheres.first() else {
            return (Vec3::ZERO, 0.0);
        };
        let (min, max) = spheres.iter().fold(
            (first.0 - first.1, first.0 + first.1),
            |(min, max), (center, radius)| (min.min(*center - *radius), max.max(*center + *radius)),
        );
        let center = (min + max) * 0.5;
        let radius = spheres
            .iter()
            .map(|(at, radius)| at.distance(center) + radius)
            .fold(0.0_f32, f32::max);
        (center, radius)
    }
}

#[derive(Clone, Debug)]
pub struct SkinPose {
    pub binding: Arc<SkinBinding>,
    pub skin: Vec<Mat4>,
    pub scale: Vec3,
}

#[derive(Clone, Default)]
pub(crate) struct BindingCache(Arc<std::sync::Mutex<Option<(u64, Arc<SkinBinding>)>>>);

impl BindingCache {
    pub(crate) fn get_or(&self, key: u64, make: impl FnOnce() -> SkinBinding) -> Arc<SkinBinding> {
        let mut cached = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((kept, binding)) = cached.as_ref()
            && *kept == key
        {
            return binding.clone();
        }
        let binding = Arc::new(make());
        *cached = Some((key, binding.clone()));
        binding
    }
}

impl PartialEq for BindingCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for BindingCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BindingCache")
    }
}

#[derive(Clone, Default)]
pub(crate) struct PoseCache(Arc<std::sync::Mutex<Option<(u64, Arc<Vec<RenderVertex>>)>>>);

impl PoseCache {
    pub(crate) fn get_or(
        &self,
        key: u64,
        make: impl FnOnce() -> Vec<RenderVertex>,
    ) -> Arc<Vec<RenderVertex>> {
        let mut cached = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((kept, vertices)) = cached.as_ref()
            && *kept == key
        {
            return vertices.clone();
        }
        let vertices = Arc::new(make());
        *cached = Some((key, vertices.clone()));
        vertices
    }
}

impl PartialEq for PoseCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for PoseCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PoseCache")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> MeshDeformation {
        let mut deformation = MeshDeformation {
            bones: vec![
                SkinBone {
                    name: "Upper".into(),
                    rest_position: Vec3::ZERO,
                    rest_rotation: Quat::IDENTITY,
                },
                SkinBone {
                    name: "Lower".into(),
                    rest_position: Vec3::new(2.0, 0.0, 0.0),
                    rest_rotation: Quat::IDENTITY,
                },
            ],
            ..Default::default()
        };
        deformation.set_vertex_weights(0, &[(0, 1.0)]);
        deformation.set_vertex_weights(1, &[(1, 3.0), (0, 1.0)]);
        deformation.morphs.push(MorphTarget {
            name: "Bulge".into(),
            deltas: vec![Vec3::ZERO, Vec3::Y],
            weight: 0.0,
        });
        deformation
    }

    #[test]
    fn weights_are_normalized_and_bones_follow_pose() {
        let mut deformation = arm();
        assert_eq!(deformation.vertex_weights(1), vec![(1, 0.75), (0, 0.25)]);
        let bent = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let skin = deformation.skin_matrices(|name| match name {
            "Lower" => Some((Vec3::new(2.0, 0.0, 0.0), bent)),
            _ => None,
        });
        deformation.set_vertex_weights(2, &[(1, 1.0)]);
        let swung = deformation.deform_point(2, Vec3::new(3.0, 0.0, 0.0), Vec3::ONE, &skin);
        assert!(swung.distance(Vec3::new(2.0, 1.0, 0.0)) < 1e-5, "{swung}");
        let scaled = deformation.deform_point(2, Vec3::new(6.0, 0.0, 0.0), Vec3::splat(0.5), &skin);
        assert!(scaled.distance(Vec3::new(4.0, 2.0, 0.0)) < 1e-5, "{scaled}");
        deformation.morph_mut("Bulge").unwrap().weight = 0.5;
        let rest = deformation.deform_point(1, Vec3::ZERO, Vec3::ONE, &[Mat4::IDENTITY; 2]);
        assert!(rest.distance(Vec3::new(0.0, 0.5, 0.0)) < 1e-5);
    }

    #[test]
    fn scaled_bone_stretches_about_pivot() {
        let mut deformation = arm();
        deformation.set_vertex_weights(2, &[(1, 1.0)]);
        let turned = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let skin = deformation.scaled_skin_matrices(|name| match name {
            "Lower" => Some((Vec3::new(2.0, 0.0, 0.0), turned, Vec3::new(3.0, 1.0, 1.0))),
            _ => None,
        });
        let stretched = deformation.deform_point(2, Vec3::new(3.0, 0.0, 0.0), Vec3::ONE, &skin);
        assert!(
            stretched.distance(Vec3::new(2.0, 3.0, 0.0)) < 1e-5,
            "{stretched}"
        );
    }

    #[test]
    fn large_finite_weights_and_sparse_decoded_slots_are_normalized() {
        let mut deformation = arm();
        deformation.set_vertex_weights(0, &[(0, f32::MAX), (1, f32::MAX)]);
        assert_eq!(deformation.vertex_weights(0), [(0, 0.5), (1, 0.5)]);
        deformation.weights[0] = [(NO_BONE, 0.0), (1, 2.0), (NO_BONE, 0.0), (NO_BONE, 0.0)];
        let decoded = MeshDeformation::decode(&deformation.encode()).unwrap();
        assert_eq!(decoded.vertex_weights(0), [(1, 1.0)]);
    }

    pub(crate) fn bent_bar() -> (asterune_geometry::BakedGeometry, MeshDeformation, Vec<Mat4>) {
        let mesh =
            asterune_geometry::part_mesh(asterune_geometry::Shape::Block, Vec3::new(4.0, 1.0, 1.0));
        let baked = asterune_geometry::BakedGeometry::from_mesh(&mesh);
        let mut deformation = arm();
        for (slot, position) in mesh.positions.iter().enumerate() {
            let lower = ((position.x + 2.0) / 4.0).clamp(0.0, 1.0);
            deformation.set_vertex_weights(slot, &[(0, 1.0 - lower), (1, lower)]);
        }
        let skin = deformation.skin_matrices(|name| match name {
            "Upper" => Some((Vec3::new(0.0, 0.5, 0.0), Quat::from_rotation_y(0.4))),
            "Lower" => Some((
                Vec3::new(1.5, 1.0, -0.5),
                Quat::from_rotation_z(1.2) * Quat::from_rotation_x(0.3),
            )),
            _ => None,
        });
        (baked, deformation, skin)
    }

    #[test]
    fn skin_bounds_hold_every_posed_vertex() {
        let (baked, deformation, skin) = bent_bar();
        let binding = SkinBinding::new(&deformation, &baked);
        assert_eq!(binding.bones.len(), baked.vertices.len());
        for scale in [Vec3::ONE, Vec3::new(0.5, 2.0, 1.0)] {
            let (center, radius) = binding.bounds(&skin, scale);
            for vertex in deformation.deform(&baked, scale, &skin) {
                let distance = Vec3::from_array(vertex.position).distance(center);
                assert!(
                    distance <= radius + 1e-4,
                    "{distance} > {radius} at {scale}"
                );
            }
        }
    }

    #[test]
    fn deformation_round_trips_and_rejects_garbage() {
        let mut deformation = arm();
        deformation.morph_mut("Bulge").unwrap().weight = 0.25;
        let bytes = deformation.encode();
        assert_eq!(MeshDeformation::decode(&bytes), Some(deformation));
        assert_eq!(MeshDeformation::decode(b"AMD1\xff\xff\xff\xff"), None);
        assert_eq!(MeshDeformation::decode(&bytes[..bytes.len() - 3]), None);
    }
}
