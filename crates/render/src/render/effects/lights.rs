use asterune_runtime::PrimitiveCollider;
use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LightKind {
    #[default]
    Point,
    Spot {
        direction: Vec3,
        angle: f32,
    },
    Surface {
        direction: Vec3,
        angle: f32,
        axis_u: Vec3,
        axis_v: Vec3,
    },
    Area {
        direction: Vec3,
        axis_u: Vec3,
        axis_v: Vec3,
        two_sided: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightLayers {
    #[default]
    Both,
    World,
    Viewmodel,
}

impl LightLayers {
    pub(crate) fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::World,
            2 => Self::Viewmodel,
            _ => Self::Both,
        }
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn blocked_by_viewmodel(self) -> bool {
        self != Self::World
    }

    pub(crate) fn mask(self) -> u32 {
        match self {
            Self::Both => 0b11,
            Self::World => 0b01,
            Self::Viewmodel => 0b10,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LocalLight {
    pub kind: LightKind,
    pub position: Vec3,
    pub color: Vec3,
    pub brightness: f32,
    pub range: f32,
    pub shadows: bool,
    pub source_radius: f32,
    pub layers: LightLayers,
    pub volumetric: f32,
    pub contact_shadows: bool,
    pub facing: Vec3,
    pub reference: Vec3,
    pub textures: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightOccluder {
    pub collider: PrimitiveCollider,
    pub opacity: f32,
    pub surface: Option<SurfaceCells>,
}

#[derive(Clone, Debug)]
pub struct SurfaceCells(pub std::sync::Arc<[glam::IVec3]>);

impl PartialEq for SurfaceCells {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl LocalLight {
    pub(super) fn attenuation(self, point: Vec3) -> f32 {
        let source_position = match self.kind {
            LightKind::Surface { axis_u, axis_v, .. } | LightKind::Area { axis_u, axis_v, .. } => {
                let project = |axis: Vec3| {
                    let extent = axis.length();
                    if extent <= 0.001 {
                        Vec3::ZERO
                    } else {
                        axis / extent
                            * (point - self.position)
                                .dot(axis / extent)
                                .clamp(-extent, extent)
                    }
                };
                self.position + project(axis_u) + project(axis_v)
            }
            _ => self.position,
        };
        let delta = source_position - point;
        let distance = delta.length();
        if distance >= self.range.max(0.001) {
            return 0.0;
        }
        let direction_to_light = delta / distance.max(0.001);
        let cone = match self.kind {
            LightKind::Point => 1.0,
            LightKind::Area {
                direction,
                two_sided,
                ..
            } => {
                let facing = (-direction_to_light).dot(direction.normalize_or_zero());
                if two_sided {
                    facing.abs().clamp(0.0, 1.0)
                } else {
                    facing.clamp(0.0, 1.0)
                }
            }
            LightKind::Spot { direction, angle }
            | LightKind::Surface {
                direction, angle, ..
            } => {
                let outer = (angle.clamp(0.0, 180.0).to_radians() * 0.5).cos();
                let inner = outer + (1.0 - outer) * 0.35;
                let axis_cosine = (-direction_to_light).dot(direction.normalize_or_zero());
                let t = ((axis_cosine - outer) / (inner - outer).max(1e-4)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
        };
        ((1.0 - distance * distance / self.range.max(0.001).powi(2))
            * self.brightness.max(0.0)
            * cone)
            .clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_light_attenuates_to_range() {
        let point = LocalLight {
            kind: LightKind::Point,
            position: Vec3::ZERO,
            color: Vec3::ONE,
            brightness: 1.0,
            range: 10.0,
            shadows: false,
            ..Default::default()
        };
        assert!(
            point.attenuation(Vec3::new(0.0, 0.0, 1.0))
                > point.attenuation(Vec3::new(0.0, 0.0, 9.0))
        );
        assert!(
            (point.attenuation(Vec3::new(0.0, 0.0, 9.0)) - 0.19).abs() < 0.0001,
            "legacy light-grid attenuation is 1-distance-squared/range-squared"
        );
        assert_eq!(point.attenuation(Vec3::Z * 10.0), 0.0);
    }

    #[test]
    fn spot_cone_falloff_at_edge() {
        let light = LocalLight {
            kind: LightKind::Spot {
                direction: -Vec3::Y,
                angle: 60.0,
            },
            position: Vec3::new(0.0, 20.0, 0.0),
            color: Vec3::ONE,
            brightness: 1.0,
            range: 60.0,
            shadows: false,
            ..Default::default()
        };
        let on_axis = light.attenuation(Vec3::ZERO);
        let inner = light.attenuation(Vec3::new(4.0, 0.0, 0.0));
        assert!(
            inner > on_axis * 0.9,
            "the beam must not fall away immediately off axis"
        );
        let outside = light.attenuation(Vec3::new(20.0, 0.0, 0.0));
        assert_eq!(outside, 0.0);
    }

    #[test]
    fn surface_light_uses_emitting_rectangle() {
        let point = LocalLight {
            kind: LightKind::Point,
            position: Vec3::ZERO,
            color: Vec3::ONE,
            brightness: 1.0,
            range: 10.0,
            shadows: false,
            ..Default::default()
        };
        let surface = LocalLight {
            kind: LightKind::Surface {
                direction: Vec3::X,
                angle: 180.0,
                axis_u: Vec3::Y * 4.0,
                axis_v: Vec3::Z * 4.0,
            },
            ..point
        };
        let sample = Vec3::new(1.0, 3.0, 0.0);
        assert!(
            surface.attenuation(sample) > point.attenuation(sample),
            "the surface source must use the closest point on its emitting face"
        );
    }
}
