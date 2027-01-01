use bytemuck::{Pod, Zeroable};

use crate::render::gfx::Gfx;
use crate::render::world_variants::LightFacts;

pub const MAX_LOCAL_LIGHTS: usize = 4096;
pub(crate) const MAX_LIGHT_NODES: usize = MAX_LOCAL_LIGHTS * 2 - 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuLocalLight {
    pub data: [[f32; 4]; 4],
    pub axis: [f32; 4],
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct LightNode {
    min: [f32; 3],
    light: u32,
    max: [f32; 3],
    escape: u32,
}

fn cone_offsets(dir: glam::Vec3, range: f32, cos_a: f32) -> (glam::Vec3, glam::Vec3) {
    let cos_a = cos_a.clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
    let mut min_off = [0.0_f32; 3];
    let mut max_off = [0.0_f32; 3];
    for i in 0..3 {
        let d = dir[i];
        let s = (1.0 - d * d).max(0.0).sqrt();
        let max_u = if d >= cos_a {
            1.0
        } else {
            (d * cos_a + s * sin_a).min(1.0)
        };
        let min_u = if -d >= cos_a {
            -1.0
        } else {
            (d * cos_a - s * sin_a).max(-1.0)
        };
        min_off[i] = range * min_u.min(0.0) - 1e-3;
        max_off[i] = range * max_u.max(0.0) + 1e-3;
    }
    (
        glam::Vec3::from_array(min_off),
        glam::Vec3::from_array(max_off),
    )
}

fn light_bounds(light: &GpuLocalLight) -> (glam::Vec3, glam::Vec3) {
    let position = glam::Vec3::from_slice(&light.data[0]);
    let kind = light.data[0][3];
    let range = light.data[3][0].max(0.001);
    if kind > 0.5 && kind < 1.5 {
        let dir = glam::Vec3::from_slice(&light.data[2]);
        let dir_len = dir.length();
        if dir_len > 1e-6 {
            let (min_off, max_off) = cone_offsets(dir / dir_len, range, light.data[2][3]);
            return (position + min_off, position + max_off);
        }
    }
    if kind > 2.5 && kind < 3.5 {
        let dir = glam::Vec3::from_slice(&light.data[2]);
        let dir_len = dir.length();
        if dir_len > 1e-6 {
            let normal = dir / dir_len;
            let axis_u = glam::Vec3::from_slice(&light.axis);
            let axis_v =
                normal.cross(axis_u.normalize_or_zero()).normalize_or_zero() * light.data[3][2];
            let rect = axis_u.abs() + axis_v.abs();
            let (min_off, max_off) = cone_offsets(normal, range, 0.0);
            return (position - rect + min_off, position + rect + max_off);
        }
    }
    let mut extent = glam::Vec3::splat(range);
    if kind > 1.5 {
        let axis_u = glam::Vec3::from_slice(&light.axis);
        let normal = glam::Vec3::from_slice(&light.data[2]);
        let axis_v =
            normal.cross(axis_u.normalize_or_zero()).normalize_or_zero() * light.data[3][2];
        extent += axis_u.abs() + axis_v.abs();
    }
    (position - extent, position + extent)
}

#[derive(Default)]
pub(crate) struct LightTree {
    lights: Vec<GpuLocalLight>,
    nodes: Vec<LightNode>,
    indices: Vec<usize>,
    bounds: Vec<(glam::Vec3, glam::Vec3)>,
    bounds_changed: bool,
    revision: u64,
}

impl LightTree {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn node_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.nodes)
    }

    pub(crate) fn update(&mut self, lights: &[GpuLocalLight]) -> bool {
        assert!(lights.len() <= MAX_LOCAL_LIGHTS);
        if self.lights == lights {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.bounds_changed = self.bounds.len() != lights.len()
            || !self
                .bounds
                .iter()
                .copied()
                .eq(lights.iter().map(light_bounds));
        self.lights.clear();
        self.lights.extend_from_slice(lights);
        if !self.bounds_changed {
            return true;
        }
        self.bounds.clear();
        self.bounds.extend(lights.iter().map(light_bounds));
        self.nodes.clear();
        self.indices.clear();
        self.indices.extend(0..lights.len());
        if !lights.is_empty() {
            Self::build(
                &self.lights,
                &self.bounds,
                &mut self.nodes,
                &mut self.indices,
            );
        }
        true
    }

    fn build(
        lights: &[GpuLocalLight],
        bounds: &[(glam::Vec3, glam::Vec3)],
        nodes: &mut Vec<LightNode>,
        indices: &mut [usize],
    ) {
        let slot = nodes.len();
        let mut min = glam::Vec3::splat(f32::INFINITY);
        let mut max = glam::Vec3::splat(f32::NEG_INFINITY);
        for &index in indices.iter() {
            let (low, high) = bounds[index];
            min = min.min(low);
            max = max.max(high);
        }
        nodes.push(LightNode {
            min: min.to_array(),
            light: if indices.len() == 1 {
                indices[0] as u32 + 1
            } else {
                0
            },
            max: max.to_array(),
            escape: 0,
        });
        if indices.len() > 1 {
            let extent = max - min;
            let axis = if extent.x >= extent.y && extent.x >= extent.z {
                0
            } else if extent.y >= extent.z {
                1
            } else {
                2
            };
            let mid = indices.len() / 2;
            indices.select_nth_unstable_by(mid, |&a, &b| {
                lights[a].data[0][axis]
                    .total_cmp(&lights[b].data[0][axis])
                    .then(a.cmp(&b))
            });
            let (left, right) = indices.split_at_mut(mid);
            Self::build(lights, bounds, nodes, left);
            Self::build(lights, bounds, nodes, right);
        }
        nodes[slot].escape = nodes.len() as u32;
    }
}

impl Gfx {
    pub fn write_local_lights(&self, lights: &[GpuLocalLight]) {
        let facts = LightFacts::of(lights);
        self.world_variants
            .update_scene(|scene| scene.lights = facts);
        #[cfg(feature = "render-atmosphere")]
        self.volumetric_fog
            .set_lamps(lights.iter().any(|light| light.extra[2] > 0.0));
        #[cfg(feature = "render-atmosphere")]
        self.volumetric_fog.set_lamp_list(
            lights
                .iter()
                .enumerate()
                .filter(|(_, light)| light.extra[2] > 0.0)
                .map(|(index, _)| index),
        );
        let mut tree = self.light_tree.borrow_mut();
        if tree.update(lights) && !lights.is_empty() {
            self.light_clusters.invalidate();
            self.queue
                .write_buffer(&self.local_light_buf, 0, bytemuck::cast_slice(lights));
            if tree.bounds_changed {
                self.queue
                    .write_buffer(&self.light_tree_buf, 0, bytemuck::cast_slice(&tree.nodes));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn point(position: Vec3, range: f32) -> GpuLocalLight {
        GpuLocalLight {
            data: [
                position.extend(0.0).to_array(),
                [1.0; 4],
                [0.0; 4],
                [range, 0.0, 0.0, 0.0],
            ],
            axis: [0.0; 4],
            extra: [0.0; 4],
        }
    }

    fn query(tree: &LightTree, position: Vec3) -> (Vec<usize>, usize) {
        let mut hits = Vec::new();
        let mut index = 0;
        let mut visits = 0;
        while index < tree.nodes.len() {
            let node = tree.nodes[index];
            visits += 1;
            if position.cmplt(Vec3::from(node.min)).any()
                || position.cmpgt(Vec3::from(node.max)).any()
            {
                assert!(node.escape as usize > index);
                index = node.escape as usize;
                continue;
            }
            index += 1;
            if node.light != 0 {
                hits.push(node.light as usize - 1);
            }
        }
        hits.sort_unstable();
        (hits, visits)
    }

    #[test]
    fn light_tree_matches_brute_force() {
        let lights: Vec<_> = (0..MAX_LOCAL_LIGHTS)
            .map(|i| {
                point(
                    Vec3::new((i % 16) as f32, ((i / 16) % 16) as f32, (i / 256) as f32) * 32.0,
                    5.0,
                )
            })
            .collect();
        let mut tree = LightTree::default();
        assert!(tree.update(&lights));
        assert_eq!(tree.nodes.len(), MAX_LIGHT_NODES);
        for i in (0..lights.len()).step_by(7) {
            let position = Vec3::from_slice(&lights[i].data[0]) + Vec3::splat(2.0);
            let brute: Vec<_> = lights
                .iter()
                .enumerate()
                .filter_map(|(i, light)| {
                    let (min, max) = light_bounds(light);
                    (position.cmpge(min).all() && position.cmple(max).all()).then_some(i)
                })
                .collect();
            let (hits, visits) = query(&tree, position);
            assert_eq!(hits, brute);
            assert!(
                visits <= 25,
                "{visits} node visits vs 4096 full light evaluations"
            );
        }
        assert_eq!(query(&tree, Vec3::splat(-1000.0)), (vec![], 1));
    }

    #[test]
    fn light_tree_overlap_and_cache_invalidation() {
        let mut lights = vec![point(Vec3::ZERO, 10.0); MAX_LOCAL_LIGHTS];
        let mut tree = LightTree::default();
        assert!(tree.update(&lights));
        assert_eq!(query(&tree, Vec3::ZERO).0.len(), MAX_LOCAL_LIGHTS);
        assert!(!tree.update(&lights));
        let saved_nodes = bytemuck::cast_slice::<_, u8>(&tree.nodes).to_vec();
        lights[5].data[1][3] = 2.0;
        assert!(tree.update(&lights));
        assert!(!tree.bounds_changed);
        assert_eq!(bytemuck::cast_slice::<_, u8>(&tree.nodes), saved_nodes);
        lights[3000].data[0][0] = 100.0;
        lights[5].data[1][3] = 2.0;
        assert!(tree.update(&lights));
        assert_eq!(query(&tree, Vec3::ZERO).0.len(), MAX_LOCAL_LIGHTS - 1);
        assert_eq!(query(&tree, Vec3::new(100.0, 0.0, 0.0)).0, [3000]);
        assert!(tree.update(&[]));
        assert!(tree.nodes.is_empty());
        assert!(tree.update(&lights[..1]));
        assert_eq!(query(&tree, Vec3::ZERO).0, [0]);
    }

    #[test]
    fn light_tree_area_light_bounds() {
        let rotation = glam::Quat::from_rotation_z(0.7) * glam::Quat::from_rotation_x(0.4);
        let normal = rotation * Vec3::Y;
        let u = rotation * Vec3::X * 50.0;
        let v = normal.cross(u.normalize()) * 30.0;
        let mut light = point(Vec3::new(100.0, -30.0, 2.0), 10.0);
        light.data[0][3] = 2.0;
        light.data[2] = normal.extend(0.0).to_array();
        light.data[3][2] = 30.0;
        light.axis = u.extend(0.0).to_array();
        let mut tree = LightTree::default();
        tree.update(&[light]);
        for a in [-1.0, 1.0] {
            for b in [-1.0, 1.0] {
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    let receiver = Vec3::from_slice(&light.data[0]) + u * a + v * b + axis * 9.9;
                    assert_eq!(query(&tree, receiver).0, [0]);
                }
            }
        }
    }

    #[test]
    fn spot_light_bounds_exclude_behind_and_outside_cone() {
        let mut spot = point(Vec3::new(0.0, 10.0, 0.0), 10.0);
        spot.data[0][3] = 1.0;
        spot.data[2] = [0.0, -1.0, 0.0, 30.0_f32.to_radians().cos()];
        let mut tree = LightTree::default();
        tree.update(&[spot]);
        assert_eq!(query(&tree, Vec3::new(0.0, 9.5, 0.0)).0, [0]);
        assert_eq!(query(&tree, Vec3::new(0.0, 0.1, 0.0)).0, [0]);
        assert_eq!(query(&tree, Vec3::new(4.9, 1.4, 0.0)).0, [0]);
        assert_eq!(
            query(&tree, Vec3::new(0.0, 11.0, 0.0)).0,
            Vec::<usize>::new()
        );
        assert_eq!(
            query(&tree, Vec3::new(6.0, 5.0, 0.0)).0,
            Vec::<usize>::new()
        );
    }

    #[test]
    fn one_sided_area_light_bounds_exclude_back_halfspace() {
        let mut area = point(Vec3::new(0.0, 5.0, 0.0), 10.0);
        area.data[0][3] = 3.0;
        area.data[2] = [0.0, -1.0, 0.0, 0.0];
        area.data[3][2] = 1.5;
        area.axis = [2.0, 0.0, 0.0, 0.0];
        let mut tree = LightTree::default();
        tree.update(&[area]);
        assert_eq!(query(&tree, Vec3::new(2.0, 4.5, 1.5)).0, [0]);
        assert_eq!(query(&tree, Vec3::new(0.0, -4.9, 0.0)).0, [0]);
        assert_eq!(
            query(&tree, Vec3::new(0.0, 6.0, 0.0)).0,
            Vec::<usize>::new()
        );
    }
}
