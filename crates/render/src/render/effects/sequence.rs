use asterune_runtime::instance::{ColorSequenceComponent, NumberSequenceComponent};
use glam::Vec3;

#[derive(Clone, Debug, PartialEq)]
pub enum NumberSequenceCurve {
    Constant(f32, f32),
    Keys(std::sync::Arc<[(f32, f32, f32)]>),
}

impl NumberSequenceCurve {
    pub fn constant(value: f32) -> Self {
        Self::Constant(value, 0.0)
    }

    pub(crate) fn from_component(value: &NumberSequenceComponent) -> Self {
        let mut keys: Vec<_> = value
            .iter()
            .map(|key| (key.time.clamp(0.0, 1.0), key.value, key.envelope.max(0.0)))
            .collect();
        if keys.is_empty() {
            return Self::constant(0.0);
        }
        if keys
            .iter()
            .all(|key| key.1 == keys[0].1 && key.2 == keys[0].2)
        {
            return Self::Constant(keys[0].1, keys[0].2);
        }
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self::Keys(keys.into())
    }

    pub fn sample(&self, t: f32, trajectory: f32, min: f32, max: f32) -> f32 {
        let (value, envelope) = self.sample_value(t);
        if envelope == 0.0 {
            return value.clamp(min, max);
        }
        let lo = (value - envelope).clamp(min, max);
        let hi = (value + envelope).clamp(min, max);
        lo + (hi - lo) * trajectory.clamp(0.0, 1.0)
    }

    fn sample_value(&self, t: f32) -> (f32, f32) {
        let keys = match self {
            Self::Constant(value, envelope) => return (*value, *envelope),
            Self::Keys(keys) => keys,
        };
        let t = t.clamp(0.0, 1.0);
        let upper = if keys.len() == 2 {
            1
        } else {
            keys.partition_point(|key| key.0 < t).clamp(1, keys.len())
        };
        let prev = keys[upper - 1];
        if let Some(next) = keys.get(upper).copied()
            && t <= next.0
        {
            let f = ((t - prev.0) / (next.0 - prev.0).max(f32::EPSILON)).clamp(0.0, 1.0);
            return (
                prev.1 + (next.1 - prev.1) * f,
                prev.2 + (next.2 - prev.2) * f,
            );
        }
        let last = keys[keys.len() - 1];
        (last.1, last.2)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColorSequenceCurve {
    Constant(Vec3),
    Keys(std::sync::Arc<[(f32, Vec3)]>),
}

impl ColorSequenceCurve {
    pub(crate) fn constant(value: Vec3) -> Self {
        Self::Constant(value)
    }

    pub(crate) fn from_component(value: &ColorSequenceComponent) -> Self {
        let mut keys: Vec<_> = value
            .iter()
            .map(|key| {
                (
                    key.time.clamp(0.0, 1.0),
                    srgb_vec3_to_linear(Vec3::from_array(key.value)),
                )
            })
            .collect();
        if keys.is_empty() {
            return Self::constant(Vec3::ONE);
        }
        if keys.iter().all(|key| key.1 == keys[0].1) {
            return Self::Constant(keys[0].1);
        }
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self::Keys(keys.into())
    }

    pub fn sample(&self, t: f32) -> Vec3 {
        let keys = match self {
            Self::Constant(value) => return *value,
            Self::Keys(keys) => keys,
        };
        let t = t.clamp(0.0, 1.0);
        let upper = if keys.len() == 2 {
            1
        } else {
            keys.partition_point(|key| key.0 < t).clamp(1, keys.len())
        };
        let prev = keys[upper - 1];
        if let Some(next) = keys.get(upper).copied()
            && t <= next.0
        {
            let f = ((t - prev.0) / (next.0 - prev.0).max(f32::EPSILON)).clamp(0.0, 1.0);
            return prev.1.lerp(next.1, f);
        }
        keys[keys.len() - 1].1
    }
}

fn srgb_vec3_to_linear(value: Vec3) -> Vec3 {
    value.max(Vec3::ZERO).min(Vec3::ONE).map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    })
}

#[cfg(feature = "particles")]
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleCurves {
    pub color: ColorSequenceCurve,
    pub transparency: NumberSequenceCurve,
    pub size: NumberSequenceCurve,
}

#[cfg(feature = "particles")]
impl Default for ParticleCurves {
    fn default() -> Self {
        Self {
            color: ColorSequenceCurve::constant(Vec3::ONE),
            transparency: NumberSequenceCurve::constant(0.0),
            size: NumberSequenceCurve::constant(1.0),
        }
    }
}

#[cfg(feature = "particles")]
impl ParticleCurves {
    pub(crate) fn shared_default() -> std::sync::Arc<Self> {
        static DEFAULT: std::sync::OnceLock<std::sync::Arc<ParticleCurves>> =
            std::sync::OnceLock::new();
        std::sync::Arc::clone(DEFAULT.get_or_init(|| std::sync::Arc::new(Self::default())))
    }

    pub fn from_components(
        color: &ColorSequenceComponent,
        transparency: &NumberSequenceComponent,
        size: &NumberSequenceComponent,
    ) -> Self {
        Self {
            color: ColorSequenceCurve::from_component(color),
            transparency: NumberSequenceCurve::from_component(transparency),
            size: NumberSequenceCurve::from_component(size),
        }
    }

    pub fn sample(&self, normalized_age: f32, trajectory: f32) -> (Vec3, f32, f32) {
        let color = self.color.sample(normalized_age);
        let transparency = self
            .transparency
            .sample(normalized_age, trajectory, 0.0, 1.0);
        let size = self
            .size
            .sample(normalized_age, trajectory, 0.0, f32::MAX)
            .max(0.0);
        (color, 1.0 - transparency, size)
    }
}

#[cfg(test)]
mod tests {
    use asterune_runtime::instance::NumberSequenceKeypointComponent;

    use super::*;

    #[test]
    fn sequence_handles_edge_case_keys() {
        assert_eq!(
            NumberSequenceCurve::from_component(&vec![]).sample(0.5, 0.5, 0.0, 10.0),
            0.0
        );
        let keys = vec![
            NumberSequenceKeypointComponent {
                time: 0.8,
                value: 8.0,
                envelope: 0.0,
            },
            NumberSequenceKeypointComponent {
                time: 0.2,
                value: 2.0,
                envelope: 0.0,
            },
            NumberSequenceKeypointComponent {
                time: 0.2,
                value: 3.0,
                envelope: 0.0,
            },
        ];
        let curve = NumberSequenceCurve::from_component(&keys);
        assert_eq!(curve.sample(-1.0, 0.5, 0.0, 10.0), 2.0);
        assert_eq!(curve.sample(2.0, 0.5, 0.0, 10.0), 8.0);
        let one = NumberSequenceCurve::from_component(&keys[..1].to_vec());
        assert_eq!(one.sample(0.0, 0.5, 0.0, 10.0), 8.0);
        assert_eq!(one.sample(1.0, 0.5, 0.0, 10.0), 8.0);
    }
}
