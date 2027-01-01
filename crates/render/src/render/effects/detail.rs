#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GeometryLod {
    Full,
    Medium,
    Low,
}

pub fn geometry_lod(distance: f32, radius: f32) -> GeometryLod {
    let screen_importance = radius.max(0.001) / distance.max(0.001);
    if screen_importance > 0.055 {
        GeometryLod::Full
    } else if screen_importance > 0.018 {
        GeometryLod::Medium
    } else {
        GeometryLod::Low
    }
}

pub(crate) const PROCEDURAL_MATERIAL_ATLAS_SIZE: u32 = 1024;

pub(crate) const PROCEDURAL_MATERIAL_MIP_LEVELS: u32 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MaterialAtlasPolicy {
    pub base_size: u32,
    pub mip_levels: u32,
}

impl Default for MaterialAtlasPolicy {
    fn default() -> Self {
        Self {
            base_size: PROCEDURAL_MATERIAL_ATLAS_SIZE,
            mip_levels: PROCEDURAL_MATERIAL_MIP_LEVELS,
        }
    }
}

impl MaterialAtlasPolicy {
    pub fn mip_for_distance(self, distance: f32, texel_world_size: f32) -> u32 {
        let footprint = (distance.max(1.0) * texel_world_size.max(0.001)).log2();
        footprint
            .floor()
            .max(0.0)
            .min(self.mip_levels.saturating_sub(1) as f32) as u32
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::render::effects::lights::{LightKind, LocalLight};
    use crate::render::effects::shadows::{MAX_LOCAL_SHADOW_CASTERS, select_local_shadow_casters};

    #[test]
    fn render_policies_bounded() {
        let point = LocalLight {
            kind: LightKind::Point,
            position: Vec3::ZERO,
            color: Vec3::ONE,
            brightness: 10.0,
            range: 30.0,
            shadows: true,
            ..Default::default()
        };
        let mut lights = vec![point; MAX_LOCAL_SHADOW_CASTERS + 4];
        lights[1].position = Vec3::splat(100.0);
        lights[2].brightness = 0.0;
        lights[3].shadows = false;
        assert_eq!(
            select_local_shadow_casters(&lights, Vec3::new(0.0, 0.0, 5.0)).len(),
            MAX_LOCAL_SHADOW_CASTERS
        );
        assert_eq!(geometry_lod(8.0, 1.0), GeometryLod::Full);
        assert_eq!(geometry_lod(80.0, 1.0), GeometryLod::Low);
        let atlas = MaterialAtlasPolicy::default();
        assert!(atlas.mip_for_distance(500.0, 0.01) > atlas.mip_for_distance(2.0, 0.01));
    }
}
