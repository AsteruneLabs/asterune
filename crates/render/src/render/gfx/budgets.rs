use crate::render::gfx::gpu_timer::GpuPassTimings;
use crate::render::schedule::Pass;

pub(crate) struct FeatureBudget {
    pub name: &'static str,
    pub passes: &'static [Pass],
    pub budget_ms: f32,
}

pub(crate) const FEATURE_BUDGETS: &[FeatureBudget] = &[
    FeatureBudget {
        name: "World geometry",
        passes: &[
            Pass::Cull,
            Pass::EntityCull,
            Pass::Prepass,
            Pass::DepthPyramid,
            Pass::Opaque,
        ],
        budget_ms: 4.5,
    },
    #[cfg(feature = "render-shadows")]
    FeatureBudget {
        name: "Shadows",
        passes: &[Pass::LocalShadows, Pass::SunShadows],
        budget_ms: 2.0,
    },
    FeatureBudget {
        name: "Transparency and water",
        passes: &[Pass::Translucent, Pass::Viewmodel],
        budget_ms: 1.25,
    },
    #[cfg(any(feature = "render-atmosphere", feature = "render-post"))]
    FeatureBudget {
        name: "Volumetric fog",
        passes: &[
            #[cfg(feature = "render-atmosphere")]
            Pass::VolumetricFog,
            #[cfg(feature = "render-post")]
            Pass::FogDiffusion,
        ],
        budget_ms: 1.0,
    },
    FeatureBudget {
        name: "Indirect light and occlusion",
        passes: &[
            Pass::ScreenLighting,
            #[cfg(feature = "render-gi")]
            Pass::GlobalIllumination,
        ],
        budget_ms: 1.75,
    },
    #[cfg(feature = "render-atmosphere")]
    FeatureBudget {
        name: "Sky and clouds",
        passes: &[Pass::Atmosphere, Pass::Clouds, Pass::CloudView],
        budget_ms: 0.75,
    },
    FeatureBudget {
        name: "Reflection probes",
        passes: &[Pass::EnvironmentCapture, Pass::ReflectionProbes],
        budget_ms: 0.75,
    },
    #[cfg(feature = "render-reflections")]
    FeatureBudget {
        name: "Screen-space reflections",
        passes: &[Pass::PlanarReflection, Pass::Reflections],
        budget_ms: 0.75,
    },
    #[cfg(feature = "particles")]
    FeatureBudget {
        name: "Particles",
        passes: &[Pass::Particles],
        budget_ms: 0.75,
    },
    FeatureBudget {
        name: "Glow and bloom",
        passes: &[
            Pass::Glow,
            #[cfg(feature = "render-post")]
            Pass::HdrEffects,
        ],
        budget_ms: 0.5,
    },
    #[cfg(feature = "render-post")]
    FeatureBudget {
        name: "Motion blur and depth of field",
        passes: &[Pass::MotionBlur, Pass::DepthOfField],
        budget_ms: 0.75,
    },
    FeatureBudget {
        name: "Interface",
        passes: &[Pass::SceneFrames, Pass::SceneSurfaces, Pass::Interface],
        budget_ms: 0.5,
    },
    FeatureBudget {
        name: "Anti-aliasing and upscaling",
        passes: &[Pass::TemporalResolve, Pass::EdgeSmoothing],
        budget_ms: 0.5,
    },
    #[cfg(feature = "render-water")]
    FeatureBudget {
        name: "Water waves and caustics",
        passes: &[Pass::Ocean, Pass::Caustics],
        budget_ms: 0.25,
    },
    FeatureBudget {
        name: "Lights",
        passes: &[Pass::LightClusters],
        budget_ms: 0.25,
    },
    FeatureBudget {
        name: "Exposure and display",
        passes: &[
            Pass::Exposure,
            Pass::Tonemap,
            Pass::PlaceEffects,
            Pass::AccessibilityFilter,
        ],
        budget_ms: 0.25,
    },
    FeatureBudget {
        name: "Game screen effects",
        passes: &[Pass::CustomEffects],
        budget_ms: 0.15,
    },
];

const BUDGET_SMOOTHING: f32 = 0.05;

#[derive(Default)]
pub struct BudgetWatch {
    smoothed: Option<[f32; Pass::COUNT]>,
}

impl BudgetWatch {
    pub fn update(&mut self, timings: &GpuPassTimings) {
        let smoothed = self.smoothed.get_or_insert(timings.pass_ms);
        for (smoothed, sample) in smoothed.iter_mut().zip(timings.pass_ms) {
            *smoothed += (sample - *smoothed) * BUDGET_SMOOTHING;
        }
    }

    pub fn over_budget(&self) -> Vec<(&'static str, f32, f32)> {
        let Some(smoothed) = &self.smoothed else {
            return Vec::new();
        };
        let mut over: Vec<_> = FEATURE_BUDGETS
            .iter()
            .map(|feature| {
                let cost = feature
                    .passes
                    .iter()
                    .map(|pass| smoothed[pass.index()])
                    .sum::<f32>();
                (feature.name, cost, feature.budget_ms)
            })
            .filter(|(_, cost, budget)| cost > budget)
            .collect();
        over.sort_by(|a, b| (b.1 / b.2).total_cmp(&(a.1 / a.2)));
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::schedule;

    #[test]
    fn passes_have_one_feature_and_budget_fits_frame() {
        for spec in schedule::FRAME {
            let owners = FEATURE_BUDGETS
                .iter()
                .filter(|feature| feature.passes.contains(&spec.pass))
                .count();
            assert_eq!(owners, 1, "{:?} belongs to {owners} features", spec.pass);
        }
        let total: f32 = FEATURE_BUDGETS
            .iter()
            .map(|feature| feature.budget_ms)
            .sum();
        assert!(total <= 1000.0 / 60.0, "{total} ms");
    }

    #[test]
    fn over_budget_feature_reported_after_sustained() {
        let mut watch = BudgetWatch::default();
        let mut timings = GpuPassTimings::default();
        timings.pass_ms[Pass::Translucent.index()] = 3.1;
        timings.pass_ms[Pass::Opaque.index()] = 1.0;
        watch.update(&timings);
        let over = watch.over_budget();
        assert_eq!(over.len(), 1);
        assert_eq!(over[0].0, "Transparency and water");
        assert!((over[0].1 - 3.1).abs() < 1e-5 && over[0].2 == 1.25);
        timings.pass_ms[Pass::Translucent.index()] = 0.5;
        watch.update(&timings);
        assert_eq!(watch.over_budget().len(), 1);
        for _ in 0..120 {
            watch.update(&timings);
        }
        assert!(watch.over_budget().is_empty());
    }
}
