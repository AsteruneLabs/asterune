use std::sync::OnceLock;

use crate::render::graph::{BuiltinPass, Resource, Stage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pass {
    EntityCull,
    #[cfg(feature = "render-shadows")]
    LocalShadows,
    #[cfg(feature = "render-shadows")]
    SunShadows,
    #[cfg(feature = "render-atmosphere")]
    Atmosphere,
    #[cfg(feature = "render-atmosphere")]
    Clouds,
    EnvironmentCapture,
    #[cfg(feature = "render-water")]
    Caustics,
    #[cfg(feature = "render-water")]
    Ocean,
    ReflectionProbes,
    #[cfg(feature = "render-gi")]
    GlobalIllumination,
    #[cfg(feature = "render-atmosphere")]
    VolumetricFog,
    Cull,
    Prepass,
    DepthPyramid,
    ScreenLighting,
    #[cfg(feature = "render-atmosphere")]
    CloudView,
    LightClusters,
    #[cfg(feature = "particles")]
    Particles,
    #[cfg(feature = "render-reflections")]
    PlanarReflection,
    Opaque,
    #[cfg(feature = "render-reflections")]
    Reflections,
    SceneSurfaces,
    Translucent,
    Viewmodel,
    Glow,
    TemporalResolve,
    #[cfg(feature = "render-post")]
    FogDiffusion,
    #[cfg(feature = "render-post")]
    MotionBlur,
    #[cfg(feature = "render-post")]
    DepthOfField,
    #[cfg(feature = "render-post")]
    HdrEffects,
    Exposure,
    Tonemap,
    EdgeSmoothing,
    PlaceEffects,
    CustomEffects,
    SceneFrames,
    Interface,
    AccessibilityFilter,
}

impl Pass {
    pub(crate) fn starts_encoder(self) -> bool {
        if cfg!(target_os = "macos") {
            return false;
        }
        #[cfg(feature = "render-shadows")]
        if self == Self::SunShadows {
            return true;
        }
        matches!(
            self,
            Self::Prepass | Self::Opaque | Self::TemporalResolve | Self::Interface
        )
    }

    pub(crate) fn once_per_frame(self) -> bool {
        #[cfg(feature = "render-shadows")]
        if matches!(self, Self::LocalShadows | Self::SunShadows) {
            return true;
        }
        #[cfg(feature = "render-gi")]
        if self == Self::GlobalIllumination {
            return true;
        }
        #[cfg(feature = "render-water")]
        if matches!(self, Self::Caustics | Self::Ocean) {
            return true;
        }
        #[cfg(feature = "particles")]
        if self == Self::Particles {
            return true;
        }
        #[cfg(feature = "render-atmosphere")]
        if matches!(self, Self::Atmosphere | Self::Clouds) {
            return true;
        }
        matches!(
            self,
            Self::EnvironmentCapture | Self::ReflectionProbes | Self::Exposure
        )
    }
}

pub struct PassSpec {
    pub pass: Pass,
    pub id: &'static str,
    pub reads: &'static [Resource],
    pub writes: &'static [Resource],
    pub stage: Stage,
    pub after: &'static [Pass],
    pub label: &'static str,
}

pub const FRAME: &[PassSpec] = &[
    PassSpec {
        pass: Pass::EntityCull,
        id: "entity_cull",
        reads: &[],
        writes: &[Resource::EntityVisibility],
        stage: Stage::Shadows,
        after: &[],
        label: "entity cull",
    },
    #[cfg(feature = "render-shadows")]
    PassSpec {
        pass: Pass::LocalShadows,
        id: "local_shadows",
        reads: &[],
        writes: &[Resource::LocalShadows],
        stage: Stage::Shadows,
        after: &[],
        label: "local shadows",
    },
    #[cfg(feature = "render-shadows")]
    PassSpec {
        pass: Pass::SunShadows,
        id: "sun_shadows",
        reads: &[Resource::EntityVisibility],
        writes: &[Resource::SunShadows],
        stage: Stage::Shadows,
        after: &[Pass::EntityCull],
        label: "sun shadows",
    },
    #[cfg(feature = "render-atmosphere")]
    PassSpec {
        pass: Pass::Atmosphere,
        id: "atmosphere",
        reads: &[],
        writes: &[Resource::Atmosphere],
        stage: Stage::World,
        after: &[],
        label: "atmosphere",
    },
    #[cfg(feature = "render-atmosphere")]
    PassSpec {
        pass: Pass::Clouds,
        id: "clouds",
        reads: &[Resource::Atmosphere],
        writes: &[Resource::Clouds],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-atmosphere")]
            Pass::Atmosphere,
        ],
        label: "clouds",
    },
    PassSpec {
        pass: Pass::EnvironmentCapture,
        id: "environment_capture",
        reads: &[
            #[cfg(feature = "render-atmosphere")]
            Resource::Clouds,
        ],
        writes: &[Resource::Environment],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-atmosphere")]
            Pass::Clouds,
        ],
        label: "environment capture",
    },
    #[cfg(feature = "render-water")]
    PassSpec {
        pass: Pass::Caustics,
        id: "caustics",
        reads: &[],
        writes: &[Resource::Caustics],
        stage: Stage::World,
        after: &[],
        label: "caustics",
    },
    #[cfg(feature = "render-water")]
    PassSpec {
        pass: Pass::Ocean,
        id: "ocean",
        reads: &[],
        writes: &[Resource::Ocean],
        stage: Stage::World,
        after: &[],
        label: "ocean waves",
    },
    PassSpec {
        pass: Pass::ReflectionProbes,
        id: "reflection_probes",
        reads: &[
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
        ],
        writes: &[Resource::ReflectionProbes],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows,
            Pass::EnvironmentCapture,
        ],
        label: "reflection probes",
    },
    #[cfg(feature = "render-gi")]
    PassSpec {
        pass: Pass::GlobalIllumination,
        id: "global_illumination",
        reads: &[
            Resource::EntityVisibility,
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
        ],
        writes: &[Resource::GlobalIllumination],
        stage: Stage::World,
        after: &[
            Pass::EntityCull,
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows,
            Pass::EnvironmentCapture,
        ],
        label: "global illumination",
    },
    #[cfg(feature = "render-atmosphere")]
    PassSpec {
        pass: Pass::VolumetricFog,
        id: "volumetric_fog",
        reads: &[
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
            #[cfg(feature = "render-gi")]
            Resource::GlobalIllumination,
        ],
        writes: &[Resource::VolumetricFog],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows,
            Pass::EnvironmentCapture,
            #[cfg(feature = "render-gi")]
            Pass::GlobalIllumination,
        ],
        label: "volumetric fog",
    },
    PassSpec {
        pass: Pass::Cull,
        id: "cull",
        reads: &[],
        writes: &[Resource::Visibility],
        stage: Stage::World,
        after: &[],
        label: "gpu cull",
    },
    PassSpec {
        pass: Pass::Prepass,
        id: "prepass",
        reads: &[Resource::Visibility],
        writes: &[Resource::SceneDepth],
        stage: Stage::World,
        after: &[Pass::Cull],
        label: "depth prepass",
    },
    PassSpec {
        pass: Pass::DepthPyramid,
        id: "depth_pyramid",
        reads: &[Resource::SceneDepth],
        writes: &[Resource::DepthPyramid],
        stage: Stage::World,
        after: &[Pass::Prepass],
        label: "depth pyramid",
    },
    PassSpec {
        pass: Pass::ScreenLighting,
        id: "screen_lighting",
        reads: &[Resource::DepthPyramid],
        writes: &[Resource::ScreenLighting],
        stage: Stage::World,
        after: &[Pass::DepthPyramid],
        label: "occlusion and indirect",
    },
    #[cfg(feature = "render-atmosphere")]
    PassSpec {
        pass: Pass::CloudView,
        id: "cloud_view",
        reads: &[Resource::Clouds, Resource::DepthPyramid],
        writes: &[Resource::CloudsInView],
        stage: Stage::World,
        after: &[Pass::Clouds, Pass::DepthPyramid],
        label: "clouds in view",
    },
    PassSpec {
        pass: Pass::LightClusters,
        id: "light_clusters",
        reads: &[],
        writes: &[Resource::LightClusters],
        stage: Stage::World,
        after: &[],
        label: "light clusters",
    },
    #[cfg(feature = "particles")]
    PassSpec {
        pass: Pass::Particles,
        id: "particles",
        reads: &[
            Resource::DepthPyramid,
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
            #[cfg(feature = "render-atmosphere")]
            Resource::CloudsInView,
            #[cfg(feature = "render-gi")]
            Resource::GlobalIllumination,
        ],
        writes: &[Resource::Particles],
        stage: Stage::World,
        after: &[
            Pass::DepthPyramid,
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows,
            Pass::EnvironmentCapture,
            #[cfg(feature = "render-atmosphere")]
            Pass::CloudView,
            #[cfg(feature = "render-gi")]
            Pass::GlobalIllumination,
        ],
        label: "particles",
    },
    PassSpec {
        pass: Pass::Opaque,
        id: "opaque",
        reads: &[
            Resource::EntityVisibility,
            Resource::Visibility,
            Resource::SceneDepth,
            Resource::ScreenLighting,
            Resource::LightClusters,
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
            Resource::ReflectionProbes,
            #[cfg(feature = "render-gi")]
            Resource::GlobalIllumination,
            #[cfg(feature = "render-atmosphere")]
            Resource::VolumetricFog,
            #[cfg(feature = "render-atmosphere")]
            Resource::CloudsInView,
            #[cfg(feature = "render-water")]
            Resource::Caustics,
            #[cfg(feature = "render-water")]
            Resource::Ocean,
        ],
        writes: &[Resource::SceneColor, Resource::SceneDepth],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-atmosphere")]
            Pass::VolumetricFog,
            Pass::ScreenLighting,
            #[cfg(feature = "render-water")]
            Pass::Caustics,
            #[cfg(feature = "render-water")]
            Pass::Ocean,
            Pass::LightClusters,
            #[cfg(feature = "render-atmosphere")]
            Pass::CloudView,
        ],
        label: "opaque",
    },
    #[cfg(feature = "render-reflections")]
    PassSpec {
        pass: Pass::PlanarReflection,
        id: "planar_reflection",
        reads: &[
            #[cfg(feature = "render-shadows")]
            Resource::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Resource::SunShadows,
            Resource::Environment,
            #[cfg(feature = "render-gi")]
            Resource::GlobalIllumination,
            Resource::ReflectionProbes,
            #[cfg(feature = "render-atmosphere")]
            Resource::VolumetricFog,
            Resource::LightClusters,
        ],
        writes: &[Resource::PlanarReflection],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows,
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows,
            Pass::EnvironmentCapture,
            #[cfg(feature = "render-gi")]
            Pass::GlobalIllumination,
            Pass::ReflectionProbes,
            #[cfg(feature = "render-atmosphere")]
            Pass::VolumetricFog,
            Pass::LightClusters,
        ],
        label: "planar reflection",
    },
    #[cfg(feature = "render-reflections")]
    PassSpec {
        pass: Pass::Reflections,
        id: "reflections",
        reads: &[Resource::SceneColor, Resource::PlanarReflection],
        writes: &[Resource::SceneColor],
        stage: Stage::World,
        after: &[Pass::Opaque, Pass::PlanarReflection],
        label: "reflections",
    },
    PassSpec {
        pass: Pass::SceneSurfaces,
        id: "scene_surfaces",
        reads: &[Resource::SceneColor],
        writes: &[Resource::SceneColor],
        stage: Stage::World,
        after: &[
            #[cfg(feature = "render-reflections")]
            Pass::Reflections,
            #[cfg(not(feature = "render-reflections"))]
            Pass::Opaque,
        ],
        label: "surface guis",
    },
    PassSpec {
        pass: Pass::Translucent,
        id: "translucent",
        reads: &[
            Resource::SceneColor,
            Resource::SceneDepth,
            #[cfg(feature = "particles")]
            Resource::Particles,
        ],
        writes: &[Resource::SceneColor],
        stage: Stage::World,
        after: &[
            Pass::SceneSurfaces,
            #[cfg(feature = "particles")]
            Pass::Particles,
        ],
        label: "sky and translucent",
    },
    PassSpec {
        pass: Pass::Viewmodel,
        id: "viewmodel",
        reads: &[Resource::SceneColor, Resource::SceneDepth],
        writes: &[Resource::SceneColor, Resource::SceneDepth],
        stage: Stage::World,
        after: &[Pass::Translucent],
        label: "view model",
    },
    PassSpec {
        pass: Pass::Glow,
        id: "glow",
        reads: &[Resource::SceneColor],
        writes: &[Resource::SceneColor],
        stage: Stage::World,
        after: &[Pass::Viewmodel],
        label: "glow",
    },
    PassSpec {
        pass: Pass::TemporalResolve,
        id: "temporal_resolve",
        reads: &[Resource::SceneColor],
        writes: &[Resource::LensColor],
        stage: Stage::Lens,
        after: &[Pass::Glow],
        label: "temporal resolve",
    },
    #[cfg(feature = "render-post")]
    PassSpec {
        pass: Pass::FogDiffusion,
        id: "fog_diffusion",
        reads: &[Resource::LensColor, Resource::SceneDepth],
        writes: &[Resource::LensColor],
        stage: Stage::Lens,
        after: &[Pass::TemporalResolve],
        label: "fog diffusion",
    },
    #[cfg(feature = "render-post")]
    PassSpec {
        pass: Pass::MotionBlur,
        id: "motion_blur",
        reads: &[Resource::LensColor],
        writes: &[Resource::LensColor],
        stage: Stage::Lens,
        after: &[Pass::FogDiffusion],
        label: "motion blur",
    },
    #[cfg(feature = "render-post")]
    PassSpec {
        pass: Pass::DepthOfField,
        id: "depth_of_field",
        reads: &[Resource::LensColor, Resource::SceneDepth],
        writes: &[Resource::LensColor],
        stage: Stage::Lens,
        after: &[Pass::MotionBlur],
        label: "depth of field",
    },
    #[cfg(feature = "render-post")]
    PassSpec {
        pass: Pass::HdrEffects,
        id: "hdr_effects",
        reads: &[Resource::LensColor, Resource::Exposure],
        writes: &[Resource::LensColor],
        stage: Stage::Lens,
        after: &[Pass::DepthOfField, Pass::Exposure],
        label: "bloom and sun rays",
    },
    PassSpec {
        pass: Pass::Exposure,
        id: "exposure",
        reads: &[Resource::SceneColor],
        writes: &[Resource::Exposure],
        stage: Stage::Lens,
        after: &[Pass::TemporalResolve],
        label: "exposure",
    },
    PassSpec {
        pass: Pass::Tonemap,
        id: "tonemap",
        reads: &[Resource::LensColor, Resource::Exposure],
        writes: &[Resource::Display],
        stage: Stage::Display,
        after: &[
            #[cfg(feature = "render-post")]
            Pass::HdrEffects,
            Pass::Exposure,
        ],
        label: "tonemap",
    },
    PassSpec {
        pass: Pass::EdgeSmoothing,
        id: "edge_smoothing",
        reads: &[Resource::Display],
        writes: &[Resource::Display],
        stage: Stage::Display,
        after: &[Pass::Tonemap],
        label: "edge smoothing",
    },
    PassSpec {
        pass: Pass::PlaceEffects,
        id: "place_effects",
        reads: &[Resource::Display],
        writes: &[Resource::Display],
        stage: Stage::Display,
        after: &[Pass::EdgeSmoothing],
        label: "place effects",
    },
    PassSpec {
        pass: Pass::CustomEffects,
        id: "custom_effects",
        reads: &[Resource::Display, Resource::SceneDepth],
        writes: &[Resource::Display],
        stage: Stage::Display,
        after: &[Pass::PlaceEffects],
        label: "shader effects",
    },
    PassSpec {
        pass: Pass::SceneFrames,
        id: "scene_frames",
        reads: &[],
        writes: &[Resource::SceneFrames],
        stage: Stage::Interface,
        after: &[],
        label: "scene frames",
    },
    PassSpec {
        pass: Pass::Interface,
        id: "interface",
        reads: &[Resource::SceneFrames, Resource::Display],
        writes: &[Resource::Display],
        stage: Stage::Interface,
        after: &[Pass::SceneFrames, Pass::CustomEffects],
        label: "interface",
    },
    PassSpec {
        pass: Pass::AccessibilityFilter,
        id: "accessibility_filter",
        reads: &[Resource::Display],
        writes: &[Resource::Display],
        stage: Stage::Interface,
        after: &[Pass::Interface],
        label: "accessibility filter",
    },
];

impl Pass {
    pub(crate) const COUNT: usize = FRAME.len();

    pub fn index(self) -> usize {
        FRAME
            .iter()
            .position(|spec| spec.pass == self)
            .expect("every pass is declared in FRAME")
    }

    pub(crate) fn spec(self) -> &'static PassSpec {
        &FRAME[self.index()]
    }

    pub(crate) fn label(self) -> &'static str {
        self.spec().label
    }
}

pub(crate) fn frame_order() -> &'static [Pass] {
    static ORDER: OnceLock<Vec<Pass>> = OnceLock::new();
    ORDER.get_or_init(|| sort(FRAME).expect("the frame's pass graph is acyclic"))
}

fn sort(table: &[PassSpec]) -> Result<Vec<Pass>, Pass> {
    let index = |pass: Pass| {
        table
            .iter()
            .position(|spec| spec.pass == pass)
            .unwrap_or_else(|| panic!("{pass:?} follows a pass the table does not declare"))
    };
    let mut waiting: Vec<usize> = table.iter().map(|spec| spec.after.len()).collect();
    let mut placed = vec![false; table.len()];
    let mut order = Vec::with_capacity(table.len());
    while order.len() < table.len() {
        let Some(next) = (0..table.len()).find(|&row| !placed[row] && waiting[row] == 0) else {
            let stuck = (0..table.len())
                .find(|&row| !placed[row])
                .expect("rows remain");
            return Err(table[stuck].pass);
        };
        placed[next] = true;
        order.push(table[next].pass);
        for (row, spec) in table.iter().enumerate() {
            if !placed[row] {
                waiting[row] -= spec
                    .after
                    .iter()
                    .filter(|&&pass| index(pass) == next)
                    .count();
            }
        }
    }
    Ok(order)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FramePass {
    pub id: &'static str,
    pub label: &'static str,
    pub stage: &'static str,
    pub module: Option<&'static str>,
    pub replaceable: bool,
    pub reads: Vec<&'static str>,
    pub writes: Vec<&'static str>,
}

pub fn frame_passes() -> Vec<FramePass> {
    frame_order()
        .iter()
        .filter_map(|pass| FRAME.iter().find(|spec| spec.pass == *pass))
        .map(|spec| FramePass {
            label: spec.label,
            id: spec.id,
            stage: spec.stage.name(),
            module: module_of(spec.pass),
            replaceable: builtin(spec).replaceable(),
            reads: spec.reads.iter().map(|resource| resource.name()).collect(),
            writes: spec.writes.iter().map(|resource| resource.name()).collect(),
        })
        .collect()
}

fn builtin(spec: &PassSpec) -> BuiltinPass {
    BuiltinPass {
        id: spec.id,
        stage: spec.stage,
        reads: spec.reads.to_vec(),
        writes: spec.writes.to_vec(),
        after: spec.after.iter().map(|pass| pass.spec().id).collect(),
    }
}

pub(crate) fn builtin_passes() -> Vec<BuiltinPass> {
    frame_order()
        .iter()
        .map(|pass| builtin(pass.spec()))
        .collect()
}

impl Pass {
    pub(crate) fn from_id(id: &str) -> Option<Pass> {
        FRAME
            .iter()
            .find(|spec| spec.id == id)
            .map(|spec| spec.pass)
    }
}

fn module_of(pass: Pass) -> Option<&'static str> {
    #[cfg(feature = "render-shadows")]
    if matches!(pass, Pass::LocalShadows | Pass::SunShadows) {
        return Some("render-shadows");
    }
    #[cfg(feature = "render-atmosphere")]
    if matches!(
        pass,
        Pass::Atmosphere | Pass::Clouds | Pass::CloudView | Pass::VolumetricFog
    ) {
        return Some("render-atmosphere");
    }
    #[cfg(feature = "render-water")]
    if matches!(pass, Pass::Caustics | Pass::Ocean) {
        return Some("render-water");
    }
    #[cfg(feature = "render-gi")]
    if pass == Pass::GlobalIllumination {
        return Some("render-gi");
    }
    #[cfg(feature = "particles")]
    if pass == Pass::Particles {
        return Some("particles");
    }
    #[cfg(feature = "render-reflections")]
    if matches!(pass, Pass::PlanarReflection | Pass::Reflections) {
        return Some("render-reflections");
    }
    #[cfg(feature = "render-post")]
    if matches!(
        pass,
        Pass::MotionBlur | Pass::DepthOfField | Pass::HdrEffects
    ) {
        return Some("render-post");
    }
    let _ = pass;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_declared_once() {
        for (row, spec) in FRAME.iter().enumerate() {
            assert_eq!(spec.pass.index(), row, "{:?} is declared twice", spec.pass);
        }
    }

    #[test]
    fn pass_order_respects_dependencies() {
        let order = frame_order();
        assert_eq!(order.len(), FRAME.len());
        let position = |pass: Pass| order.iter().position(|&p| p == pass).unwrap();
        for spec in FRAME {
            for &before in spec.after {
                assert!(
                    position(before) < position(spec.pass),
                    "{:?} must run before {:?}",
                    before,
                    spec.pass
                );
            }
        }
        #[cfg(feature = "render-post")]
        {
            let position = |pass: Pass| order.iter().position(|&p| p == pass).unwrap();
            assert!(position(Pass::Exposure) < position(Pass::HdrEffects));
        }
    }

    #[test]
    fn stages_run_in_order() {
        let stages: Vec<_> = frame_order().iter().map(|pass| pass.spec().stage).collect();
        assert!(
            stages.windows(2).all(|pair| pair[0] <= pair[1]),
            "{stages:?}"
        );
    }

    #[test]
    fn cycle_rejected() {
        const CYCLE: &[PassSpec] = &[
            PassSpec {
                pass: Pass::Opaque,
                id: "opaque",
                reads: &[],
                writes: &[],
                stage: Stage::World,
                after: &[Pass::Glow],
                label: "",
            },
            PassSpec {
                pass: Pass::Glow,
                id: "glow",
                reads: &[],
                writes: &[],
                stage: Stage::World,
                after: &[Pass::Opaque],
                label: "",
            },
        ];
        assert!(sort(CYCLE).is_err());
    }
}
