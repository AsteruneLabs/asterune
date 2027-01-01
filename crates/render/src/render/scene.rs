use glam::{Mat4, Vec3, Vec4};

#[cfg(feature = "render-shadows")]
use crate::render::{GpuMesh, geometry::drawn_as::DrawnAs};

#[derive(Clone, Copy, Debug)]
pub struct BoundingSphere {
    pub center: Vec3,
    pub radius: f32,
}

impl BoundingSphere {
    pub(crate) fn shared_with(self, other: Self) -> Option<Self> {
        let apart = self.center.distance(other.center);
        if apart > self.radius + other.radius {
            return None;
        }
        let along = (apart * apart + self.radius * self.radius - other.radius * other.radius)
            / (2.0 * apart.max(1e-6));
        if along <= 0.0 {
            return Some(self);
        }
        if along >= apart {
            return Some(other);
        }
        Some(Self {
            center: self.center.lerp(other.center, along / apart),
            radius: (self.radius * self.radius - along * along).max(0.0).sqrt(),
        })
    }
}

#[cfg(feature = "render-shadows")]
pub(crate) fn sphere_in_cascade(matrix: Mat4, sphere: BoundingSphere) -> bool {
    CascadeVolume::new(matrix).intersects(sphere)
}

#[cfg(feature = "render-shadows")]
#[derive(Clone, Copy)]
pub(crate) struct CascadeVolume {
    matrix: Mat4,
    reach: Vec3,
}

#[cfg(feature = "render-shadows")]
impl CascadeVolume {
    fn is_near(&self, other: &Self, distance: f32) -> bool {
        let moved = (self.matrix.w_axis - other.matrix.w_axis).truncate().abs();
        self.matrix.x_axis == other.matrix.x_axis
            && self.matrix.y_axis == other.matrix.y_axis
            && self.matrix.z_axis == other.matrix.z_axis
            && moved.cmple(self.reach * distance).all()
    }

    pub(crate) fn new(matrix: Mat4) -> Self {
        Self {
            matrix,
            reach: Vec3::new(
                matrix.row(0).truncate().length(),
                matrix.row(1).truncate().length(),
                matrix.row(2).truncate().length(),
            ),
        }
    }

    pub(crate) fn contains(&self, sphere: BoundingSphere) -> bool {
        let projected = self.matrix * sphere.center.extend(1.0);
        let extent = self.reach * sphere.radius;
        projected.x >= -1.0 + extent.x
            && projected.x <= 1.0 - extent.x
            && projected.y >= -1.0 + extent.y
            && projected.y <= 1.0 - extent.y
            && projected.z >= extent.z
            && projected.z <= 1.0 - extent.z
    }

    pub(crate) fn intersects(&self, sphere: BoundingSphere) -> bool {
        let projected = self.matrix * sphere.center.extend(1.0);
        let extent = self.reach * sphere.radius;
        projected.x >= -1.0 - extent.x
            && projected.x <= 1.0 + extent.x
            && projected.y >= -1.0 - extent.y
            && projected.y <= 1.0 + extent.y
            && projected.z >= -extent.z
            && projected.z <= 1.0 + extent.z
    }
}

#[cfg(feature = "render-shadows")]
#[derive(Default)]
pub(crate) struct CasterClusters {
    key: (u64, usize),
    order: Vec<u32>,
    groups: Vec<(BoundingSphere, std::ops::Range<u32>)>,
}

#[cfg(feature = "render-shadows")]
impl CasterClusters {
    const GROUP: usize = 64;

    pub(crate) fn fit(&mut self, key: u64, spheres: &[BoundingSphere]) {
        if self.key == (key, spheres.len()) && self.order.len() == spheres.len() {
            return;
        }
        self.key = (key, spheres.len());
        self.order.clear();
        self.groups.clear();
        if spheres.is_empty() {
            return;
        }
        let (low, high) = spheres.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(low, high), sphere| (low.min(sphere.center), high.max(sphere.center)),
        );
        let scale = (high - low).max_element().max(1e-3);
        let spread = |value: u32| -> u64 {
            let mut value = u64::from(value) & 0x1f_ffff;
            value = (value | value << 32) & 0x1f_0000_0000_ffff;
            value = (value | value << 16) & 0x1f_0000_ff00_00ff;
            value = (value | value << 8) & 0x100f_00f0_0f00_f00f;
            value = (value | value << 4) & 0x10c3_0c30_c30c_30c3;
            (value | value << 2) & 0x1249_2492_4924_9249
        };
        let mut keyed: Vec<(u64, u32)> = spheres
            .iter()
            .enumerate()
            .map(|(index, sphere)| {
                let at = ((sphere.center - low) / scale * 2_097_151.0).as_uvec3();
                (
                    spread(at.x) | spread(at.y) << 1 | spread(at.z) << 2,
                    index as u32,
                )
            })
            .collect();
        keyed.sort_unstable_by_key(|(code, _)| *code);
        self.order.extend(keyed.iter().map(|(_, index)| *index));
        for start in (0..self.order.len()).step_by(Self::GROUP) {
            let end = (start + Self::GROUP).min(self.order.len());
            let members = &self.order[start..end];
            let (low, high) = members.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(low, high), index| {
                    let sphere = spheres[*index as usize];
                    (
                        low.min(sphere.center - sphere.radius),
                        high.max(sphere.center + sphere.radius),
                    )
                },
            );
            let center = (low + high) * 0.5;
            let radius = members
                .iter()
                .map(|index| {
                    let sphere = spheres[*index as usize];
                    sphere.center.distance(center) + sphere.radius
                })
                .fold(0.0_f32, f32::max);
            self.groups
                .push((BoundingSphere { center, radius }, start as u32..end as u32));
        }
    }

    pub(crate) fn gather(
        &self,
        volume: &CascadeVolume,
        spheres: &[BoundingSphere],
        margin: f32,
        into: &mut Vec<u32>,
    ) {
        for (bounds, span) in &self.groups {
            let grown = BoundingSphere {
                center: bounds.center,
                radius: bounds.radius + margin,
            };
            if !volume.intersects(grown) {
                continue;
            }
            let members = &self.order[span.start as usize..span.end as usize];
            if volume.contains(grown) {
                into.extend_from_slice(members);
                continue;
            }
            into.extend(members.iter().copied().filter(|index| {
                let sphere = spheres[*index as usize];
                volume.intersects(BoundingSphere {
                    center: sphere.center,
                    radius: sphere.radius + margin,
                })
            }));
        }
    }
}

#[cfg(feature = "render-shadows")]
#[derive(Default)]
pub(crate) struct CascadeCasters {
    made: Option<(u64, CascadeVolume)>,
    pub(crate) inside: Vec<u32>,
    pub(crate) levelled: Vec<u32>,
    pub(crate) leaves: u64,
    pub(crate) revision: u64,
    settled: Settled,
}

#[cfg(feature = "render-shadows")]
#[derive(Default)]
struct Settled {
    others: (u64, (Mat4, u64)),
    levels: u64,
    late: u32,
}

#[cfg(feature = "render-shadows")]
impl CascadeCasters {
    const SLACK: f32 = 0.125;
    const MARGIN: f32 = 3.36;
    const LATE: u32 = 15;

    pub(crate) fn settle(&mut self, casters: u64, along: (Mat4, u64), levels: u64) -> u64 {
        let settled = &mut self.settled;
        let others = (casters, along);
        if settled.others == others && settled.levels != levels && settled.late < Self::LATE {
            settled.late += 1;
        } else {
            *settled = Settled {
                others,
                levels,
                late: 0,
            };
        }
        settled.levels
    }

    pub(crate) fn gather(
        &mut self,
        casters: u64,
        clusters: &CasterClusters,
        spheres: &[BoundingSphere],
        matrix: Mat4,
    ) -> bool {
        let volume = CascadeVolume::new(matrix);
        let slack = Self::SLACK / volume.reach.x.max(1e-9);
        if self
            .made
            .is_some_and(|(made, from)| made == casters && volume.is_near(&from, slack))
        {
            return false;
        }
        self.inside.clear();
        clusters.gather(&volume, spheres, Self::MARGIN + slack, &mut self.inside);
        self.inside.sort_unstable();
        self.revision = self.revision.wrapping_add(1);
        self.made = Some((casters, volume));
        true
    }

    pub(crate) fn sort_out(&mut self, casters: &[&GpuMesh], drawn: DrawnAs) {
        self.levelled.clear();
        self.leaves = 0;
        for index in &self.inside {
            let mesh = casters[*index as usize];
            if mesh.levels.is_some() {
                self.levelled.push(*index);
            }
            if mesh.alpha_masked() {
                self.leaves += u64::from(drawn.geometry(mesh).index_count / 3);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    pub fn from_view_projection(matrix: Mat4) -> Self {
        let rows = matrix.transpose().to_cols_array_2d().map(Vec4::from_array);
        let mut planes = [
            rows[3] + rows[0],
            rows[3] - rows[0],
            rows[3] + rows[1],
            rows[3] - rows[1],
            rows[3] + rows[2],
            rows[3] - rows[2],
        ];
        for plane in &mut planes {
            let length = plane.truncate().length();
            if length > f32::EPSILON {
                *plane /= length;
            }
        }
        Self { planes }
    }

    pub(crate) fn planes(&self) -> [Vec4; 6] {
        self.planes
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn bounded_by(mut self, plane: Vec4) -> Self {
        self.planes[4] = plane;
        self
    }

    pub fn intersects(self, bounds: BoundingSphere) -> bool {
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(bounds.center) + plane.w >= -bounds.radius)
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub(crate) enum RenderGroup {
    Opaque,
    OpaqueDecals,
    TransparentDecals,
    Decals,
    OpaqueCasters,
    TransparentUnsorted,
    Transparent,
    TransparentCasters,
    Viewmodel,
    ViewmodelTransparent,
}

#[cfg(test)]
impl RenderGroup {
    pub(crate) const COUNT: usize = 10;
}

#[cfg(test)]
pub(crate) struct RenderQueue<'a, T> {
    groups: [Vec<&'a T>; RenderGroup::COUNT],
}

#[cfg(test)]
impl<'a, T> RenderQueue<'a, T> {
    pub(crate) fn new() -> Self {
        Self {
            groups: std::array::from_fn(|_| Vec::new()),
        }
    }
    pub(crate) fn push(&mut self, group: RenderGroup, item: &'a T) {
        self.groups[group as usize].push(item);
    }
    pub(crate) fn group(&self, group: RenderGroup) -> &[&'a T] {
        &self.groups[group as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "render-shadows")]
    #[test]
    fn retained_casters_cover_moving_cascade() {
        let spheres: Vec<BoundingSphere> = (0..4096)
            .map(|index| BoundingSphere {
                center: Vec3::new((index % 64) as f32, 0.0, (index / 64) as f32) * 5.0,
                radius: 0.5 + (index % 7) as f32,
            })
            .collect();
        let mut clusters = CasterClusters::default();
        clusters.fit(1, &spheres);
        let mut casters = CascadeCasters::default();
        let mut gathered = 0;
        for step in 0..200 {
            let eye = Vec3::new(40.0 + step as f32, 60.0, 90.0 + step as f32 * 0.4);
            let matrix = crate::render::lighting::shadow::shadow_ortho(
                eye,
                Vec3::new(0.3, 0.9, 0.2).normalize(),
                64.0,
                2048,
                0.0,
            );
            gathered += u32::from(casters.gather(1, &clusters, &spheres, matrix));
            let volume = CascadeVolume::new(matrix);
            for (index, sphere) in spheres.iter().enumerate() {
                if volume.intersects(*sphere) {
                    assert!(casters.inside.contains(&(index as u32)), "{step}: {index}");
                }
            }
        }
        assert!((10..60).contains(&gathered), "{gathered}");
        assert!(casters.gather(2, &clusters, &spheres, Mat4::IDENTITY));
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn caster_lod_change_defers_redraw() {
        let still = (Mat4::IDENTITY, 0);
        let mut casters = CascadeCasters::default();
        assert_eq!(casters.settle(1, still, 10), 10);
        assert_eq!(casters.settle(1, still, 11), 10);
        let moved = (Mat4::from_scale(Vec3::splat(2.0)), 0);
        assert_eq!(casters.settle(1, moved, 11), 11, "another matrix");
        assert_eq!(casters.settle(2, moved, 12), 12, "other casters");
        assert_eq!(casters.settle(2, (moved.0, 1), 13), 13, "other ground");
        let waited = (0..60)
            .take_while(|_| casters.settle(2, (moved.0, 1), 14) == 13)
            .count();
        assert!((1..30).contains(&waited), "{waited}");
    }

    #[test]
    fn merged_sphere_encloses_both_inputs() {
        let ball = |x: f32, radius: f32| BoundingSphere {
            center: Vec3::new(x, 0.0, 0.0),
            radius,
        };
        let holds = |sphere: BoundingSphere, point: Vec3, slack: f32| {
            sphere.center.distance(point) <= sphere.radius + slack
        };
        for (a, b) in [
            (ball(0.0, 5.0), ball(6.0, 4.0)),
            (ball(0.0, 9.0), ball(2.0, 1.0)),
            (ball(2.0, 1.0), ball(0.0, 9.0)),
            (ball(0.0, 5.0), ball(4.8, 2.0)),
        ] {
            let shared = a.shared_with(b).unwrap();
            assert!(shared.radius <= a.radius.min(b.radius) + 1e-4);
            for i in 0..32_768 {
                let grid = Vec3::new((i % 32) as f32, (i / 32 % 32) as f32, (i / 1024) as f32);
                let point = grid * 0.625 - Vec3::splat(9.6875);
                if holds(a, point, 0.0) && holds(b, point, 0.0) {
                    assert!(holds(shared, point, 1e-3), "{a:?} {b:?} at {point}");
                }
            }
        }
        assert!(ball(0.0, 1.0).shared_with(ball(3.0, 1.0)).is_none());
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn clustered_gather_matches_testing_every_caster() {
        let mut seed = 0x2545_f491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 10_000) as f32 / 10_000.0
        };
        let spheres: Vec<BoundingSphere> = (0..5_000)
            .map(|index| BoundingSphere {
                center: Vec3::new(
                    next() * 800.0 - 400.0,
                    next() * 60.0,
                    next() * 800.0 - 400.0,
                ),
                radius: if index % 97 == 0 {
                    80.0
                } else {
                    0.5 + next() * 4.0
                },
            })
            .collect();
        let mut clusters = CasterClusters::default();
        clusters.fit(1, &spheres);
        let view = glam::camera::rh::view::look_at_mat4(
            Vec3::new(30.0, 200.0, 10.0),
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::Z,
        );
        for half in [40.0_f32, 150.0, 600.0] {
            let matrix = glam::camera::rh::proj::directx::orthographic(
                -half,
                half,
                -half * 0.5,
                half * 0.5,
                0.0,
                400.0,
            ) * view;
            let volume = CascadeVolume::new(matrix);
            for margin in [0.0, 3.36, 12.0] {
                let mut gathered = Vec::new();
                clusters.gather(&volume, &spheres, margin, &mut gathered);
                gathered.sort_unstable();
                let every: Vec<u32> = (0..spheres.len() as u32)
                    .filter(|at| {
                        let sphere = spheres[*at as usize];
                        volume.intersects(BoundingSphere {
                            center: sphere.center,
                            radius: sphere.radius + margin,
                        })
                    })
                    .collect();
                assert!(!every.is_empty(), "cascade {half} holds some");
                assert_eq!(gathered, every, "cascade {half}, margin {margin}");
            }
        }
    }

    #[test]
    fn frustum_rejects_objects_behind_camera() {
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, -Vec3::Z, Vec3::Y);
        let projection = crate::render::perspective_reverse_z(60_f32.to_radians(), 1.0, 0.1, 100.0);
        let frustum = Frustum::from_view_projection(projection * view);
        assert!(frustum.intersects(BoundingSphere {
            center: Vec3::new(0.0, 0.0, -5.0),
            radius: 1.0
        }));
        assert!(!frustum.intersects(BoundingSphere {
            center: Vec3::new(0.0, 0.0, 5.0),
            radius: 1.0
        }));
    }

    #[test]
    fn render_queue_groups() {
        let value = 1;
        let mut queue = RenderQueue::new();
        queue.push(RenderGroup::TransparentCasters, &value);
        assert_eq!(queue.group(RenderGroup::TransparentCasters), &[&1]);
        assert_eq!(RenderGroup::COUNT, 10);
        let mut layered = RenderQueue::new();
        layered.push(RenderGroup::Viewmodel, &value);
        layered.push(RenderGroup::ViewmodelTransparent, &value);
        assert_eq!(layered.group(RenderGroup::Viewmodel), &[&1]);
        assert_eq!(layered.group(RenderGroup::ViewmodelTransparent), &[&1]);
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn cascade_culling_retains_reachable_casters() {
        let view =
            glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, 100.0, 0.0), Vec3::ZERO, Vec3::Z);
        let matrix =
            glam::camera::rh::proj::directx::orthographic(-20.0, 20.0, -20.0, 20.0, 0.05, 200.0)
                * view;

        let inside = BoundingSphere {
            center: Vec3::new(5.0, 0.0, -5.0),
            radius: 1.0,
        };
        assert!(sphere_in_cascade(matrix, inside));

        let straddling = BoundingSphere {
            center: Vec3::new(20.5, 0.0, 0.0),
            radius: 2.0,
        };
        assert!(sphere_in_cascade(matrix, straddling));

        let overhead = BoundingSphere {
            center: Vec3::new(0.0, 60.0, 0.0),
            radius: 1.0,
        };
        assert!(sphere_in_cascade(matrix, overhead));

        let far_away = BoundingSphere {
            center: Vec3::new(80.0, 0.0, 0.0),
            radius: 2.0,
        };
        assert!(!sphere_in_cascade(matrix, far_away));

        let large = BoundingSphere {
            center: Vec3::new(80.0, 0.0, 0.0),
            radius: 70.0,
        };
        assert!(sphere_in_cascade(matrix, large));
    }
}
