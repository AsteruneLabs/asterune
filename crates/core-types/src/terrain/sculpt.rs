use glam::{Quat, Vec3};

use super::TerrainMaterial;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BrushShape {
    #[default]
    Sphere,
    Cube,
    Cylinder,
}

impl BrushShape {
    pub const ALL: [Self; 3] = [Self::Sphere, Self::Cube, Self::Cylinder];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sphere => "Sphere",
            Self::Cube => "Cube",
            Self::Cylinder => "Cylinder",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|shape| shape.name().eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FlattenMode {
    #[default]
    Both,
    Erode,
    Grow,
}

impl FlattenMode {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "both" => Some(Self::Both),
            "erode" | "cut" => Some(Self::Erode),
            "grow" | "fill" => Some(Self::Grow),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Both => "Both",
            Self::Erode => "Erode",
            Self::Grow => "Grow",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SculptOp {
    Add,
    Subtract,
    Grow,
    Erode,
    Smooth,
    Flatten {
        point: Vec3,
        normal: Vec3,
        mode: FlattenMode,
    },
    Paint,
    Replace {
        from: TerrainMaterial,
    },
}

impl SculptOp {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Grow => "Grow",
            Self::Erode => "Erode",
            Self::Smooth => "Smooth",
            Self::Flatten { .. } => "Flatten",
            Self::Paint => "Paint",
            Self::Replace { .. } => "Replace",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub shape: BrushShape,
    pub center: Vec3,
    pub radius: f32,
    pub half_height: f32,
    pub rotation: Quat,
    pub strength: f32,
    pub falloff: f32,
    pub material: TerrainMaterial,
    pub auto_material: bool,
    pub within: Option<(Vec3, Vec3)>,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            shape: BrushShape::Sphere,
            center: Vec3::ZERO,
            radius: 2.0,
            half_height: 2.0,
            rotation: Quat::IDENTITY,
            strength: 0.5,
            falloff: 0.3,
            material: TerrainMaterial::GRASS,
            auto_material: false,
            within: None,
        }
    }
}

impl Brush {
    fn local(&self, point: Vec3) -> Vec3 {
        self.rotation.inverse() * (point - self.center)
    }

    pub fn reach(&self, point: Vec3) -> f32 {
        if let Some((min, max)) = self.within
            && (point.cmplt(min).any() || point.cmpgt(max).any())
        {
            return f32::INFINITY;
        }
        let radius = self.radius.max(0.01);
        match self.shape {
            BrushShape::Sphere => point.distance(self.center) / radius,
            BrushShape::Cube => self.local(point).abs().max_element() / radius,
            BrushShape::Cylinder => {
                let local = self.local(point);
                let across = glam::Vec2::new(local.x, local.z).length() / radius;
                across.max(local.y.abs() / self.half_height.max(0.01))
            }
        }
    }

    #[inline(always)]
    pub fn reach_along(&self, from: Vec3, step: f32, out: &mut [f32]) {
        let place = |index: usize| from.with_x(from.x + index as f32 * step);
        if self.shape != BrushShape::Sphere {
            for (index, out) in out.iter_mut().enumerate() {
                *out = self.reach(place(index));
            }
            return;
        }
        let radius = self.radius.max(0.01);
        let (low, high) = self.within.unwrap_or((Vec3::NEG_INFINITY, Vec3::INFINITY));
        let off = from - self.center;
        let (up, along) = (off.y * off.y, off.z * off.z);
        let inside = from.y >= low.y && from.y <= high.y && from.z >= low.z && from.z <= high.z;
        for (index, out) in out.iter_mut().enumerate() {
            let x = from.x + index as f32 * step;
            let across = x - self.center.x;
            let away = (across * across + up + along).sqrt() / radius;
            let inside = inside & (x >= low.x) & (x <= high.x);
            *out = if inside { away } else { f32::INFINITY };
        }
    }

    pub fn weight(&self, point: Vec3) -> f32 {
        let reach = self.reach(point);
        let core = (1.0 - self.falloff.clamp(0.0, 1.0)).max(0.0);
        if reach <= core {
            1.0
        } else if reach >= 1.0 {
            0.0
        } else {
            let t = (reach - core) / (1.0 - core).max(1e-4);
            1.0 - t * t * (3.0 - 2.0 * t)
        }
    }
}
