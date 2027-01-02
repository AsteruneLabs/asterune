use std::borrow::Cow;

macro_rules! wgsl {
    ($id:literal) => {
        ::asterune_shaders::source($id)
    };
}

/// Joins shader pieces (`wgsl!` files, [`Wgsl`] sources, literals) into one
/// `&'static str`, made once per use site: a source can take a piece its
/// build chooses. The pieces must not change between calls (they are the
/// build's own text, never a runtime value).
macro_rules! wgsl_join {
    ($($piece:expr),* $(,)?) => {{
        static JOINED: ::std::sync::OnceLock<&'static str> = ::std::sync::OnceLock::new();
        *JOINED.get_or_init(|| {
            let mut text = ::std::string::String::new();
            $(text.push_str(&$piece);)*
            ::std::boxed::Box::leak(text.into_boxed_str())
        })
    }};
}

/// Lets the shader check build pipelines the renderer makes only on first use.
macro_rules! check_on_demand {
    ($build:expr) => {
        #[cfg(all(test, feature = "shader-check"))]
        ::inventory::submit! { crate::render::tests::shader_check::OnDemand($build) }
    };
}

#[derive(Clone, Copy)]
pub struct Wgsl(fn() -> &'static str);

impl Wgsl {
    pub const fn new(text: fn() -> &'static str) -> Self {
        Self(text)
    }

    pub fn get(self) -> &'static str {
        (self.0)()
    }
}

impl std::ops::Deref for Wgsl {
    type Target = str;

    fn deref(&self) -> &str {
        (self.0)()
    }
}

impl From<Wgsl> for Cow<'static, str> {
    fn from(source: Wgsl) -> Self {
        Cow::Borrowed(source.get())
    }
}

impl std::fmt::Display for Wgsl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.get())
    }
}

impl std::fmt::Debug for Wgsl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Wgsl({} bytes)", self.get().len())
    }
}

#[cfg(feature = "render-shadows")]
const SHADOWS_LIGHT: Wgsl = Wgsl::new(|| wgsl!("shadows_light"));
#[cfg(not(feature = "render-shadows"))]
const SHADOWS_LIGHT: Wgsl = Wgsl::new(|| wgsl!("shadows_light_absent"));

pub(crate) const LIGHTING: Wgsl = Wgsl::new(|| wgsl_join!(wgsl!("lighting"), SHADOWS_LIGHT));

#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_PHYSICAL: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("fog_grid"), wgsl!("atmosphere_physical")));
#[cfg(not(feature = "render-atmosphere"))]
const ATMOSPHERE_PHYSICAL: Wgsl = Wgsl::new(|| wgsl!("atmosphere_physical_absent"));
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_LIGHT: Wgsl = Wgsl::new(|| wgsl!("atmosphere_physical_light"));
#[cfg(not(feature = "render-atmosphere"))]
const ATMOSPHERE_LIGHT: Wgsl = Wgsl::new(|| wgsl!("atmosphere_physical_light_absent"));
#[cfg(feature = "render-atmosphere")]
const SKY_PHYSICAL: Wgsl = Wgsl::new(|| wgsl!("sky_physical"));
#[cfg(not(feature = "render-atmosphere"))]
const SKY_PHYSICAL: Wgsl = Wgsl::new(|| wgsl!("sky_physical_absent"));

pub(crate) const ATMOSPHERE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("atmosphere_uniforms"),
        ATMOSPHERE_PHYSICAL,
        wgsl!("fog_layer"),
        wgsl!("atmosphere"),
        ATMOSPHERE_LIGHT,
    )
});

#[cfg(feature = "render-water")]
const CAUSTICS_LIGHT: Wgsl = Wgsl::new(|| wgsl!("caustics_light"));
#[cfg(not(feature = "render-water"))]
const CAUSTICS_LIGHT: Wgsl = Wgsl::new(|| wgsl!("caustics_light_absent"));

#[cfg(feature = "render-water")]
const WATERSIDE_LIGHT: Wgsl = Wgsl::new(|| wgsl!("waterside_light"));
#[cfg(not(feature = "render-water"))]
const WATERSIDE_LIGHT: Wgsl = Wgsl::new(|| wgsl!("waterside_light_absent"));

#[cfg(feature = "render-terrain")]
const TERRAIN_SURFACE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("terrain_vertex"), wgsl!("terrain_surface")));
#[cfg(not(feature = "render-terrain"))]
const TERRAIN_SURFACE: Wgsl = Wgsl::new(|| "");
#[cfg(feature = "render-terrain")]
const TERRAIN_MATERIAL: Wgsl = Wgsl::new(|| wgsl!("materials/terrain"));
#[cfg(not(feature = "render-terrain"))]
const TERRAIN_MATERIAL: Wgsl = Wgsl::new(|| "");
#[cfg(all(feature = "render-gi", feature = "render-terrain"))]
const GI_VOXELIZE_TERRAIN: Wgsl = Wgsl::new(|| wgsl!("gi_voxelize_terrain"));
#[cfg(all(feature = "render-gi", not(feature = "render-terrain")))]
const GI_VOXELIZE_TERRAIN: Wgsl = Wgsl::new(|| "");

#[cfg(feature = "render-reflections")]
const WORLD_OUT: Wgsl = Wgsl::new(|| wgsl!("world_out"));
#[cfg(not(feature = "render-reflections"))]
const WORLD_OUT: Wgsl = Wgsl::new(|| wgsl!("world_out_absent"));

#[cfg_attr(not(test), allow(dead_code))]
pub(super) const CAMERA_UNIFORMS_SOURCE: Wgsl = Wgsl::new(|| wgsl!("camera_uniforms"));

pub(super) const WORLD_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        wgsl!("model_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("materials/common"),
        wgsl!("materials/table"),
        wgsl!("materials/pack"),
        TERRAIN_MATERIAL,
        wgsl!("materials/decal"),
        wgsl!("materials/script"),
        wgsl!("world"),
        WORLD_OUT,
        TERRAIN_SURFACE,
        CAUSTICS_LIGHT,
        WATERSIDE_LIGHT,
    )
});
#[cfg(feature = "render-gi")]
pub(super) const GI_VOXELIZE_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        wgsl!("model_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("materials/common"),
        wgsl!("materials/table"),
        wgsl!("materials/pack"),
        TERRAIN_MATERIAL,
        wgsl!("materials/decal"),
        wgsl!("materials/script"),
        wgsl!("world"),
        WORLD_OUT,
        TERRAIN_SURFACE,
        wgsl!("gi_voxelize"),
        GI_VOXELIZE_TERRAIN,
        CAUSTICS_LIGHT,
        WATERSIDE_LIGHT,
    )
});
#[cfg(feature = "render-gi")]
pub(super) const GI_LIGHT_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("gi_trace"),
        wgsl!("gi_light"),
    )
});
#[cfg(feature = "render-gi")]
pub(super) const GI_DUMP_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("gi_probe_dump"),
    )
});
#[cfg(feature = "render-gi")]
pub(super) const GI_TRACE_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("gi_trace"),
        wgsl!("gi_hit"),
        wgsl!("gi_probe_trace"),
    )
});

#[cfg(all(feature = "render-shadows", feature = "render-terrain"))]
pub(super) const TERRAIN_SHADOW_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("terrain_vertex"), wgsl!("terrain_shadow")));
#[cfg(feature = "render-terrain")]
pub(super) const TERRAIN_RELIEF_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("terrain_vertex"), wgsl!("terrain_relief")));
pub(super) const GLOW_CHAIN_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("glow_common"), wgsl!("glow_chain")));
pub(super) const GLOW_SOURCE_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        wgsl!("model_uniforms"),
        ATMOSPHERE,
        wgsl!("glow_source"),
    )
});
pub(super) const SKY_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("atmosphere_uniforms"),
        ATMOSPHERE_PHYSICAL,
        wgsl!("fog_layer"),
        wgsl!("sky"),
        SKY_PHYSICAL,
    )
});
#[cfg(feature = "render-shadows")]
pub(super) const SHADOW_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("model_uniforms"), wgsl!("shadow")));
#[cfg(any(feature = "render-water", test))]
pub(super) const WATER_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        wgsl!("model_uniforms"),
        ATMOSPHERE,
        wgsl!("screen_trace"),
        LIGHTING,
        wgsl!("light_probes"),
        wgsl!("water"),
        CAUSTICS_LIGHT,
    )
});
#[cfg(any(feature = "render-water", test))]
pub(super) const WATER_DEPTH_SHADER_SOURCE: Wgsl = Wgsl::new(|| wgsl!("water_depth"));
pub(super) const ENVIRONMENT_PREFILTER_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl!("environment_prefilter"));

pub(crate) fn assembled_sources() -> Vec<(&'static str, &'static str)> {
    #[cfg_attr(
        not(any(
            feature = "render-gi",
            feature = "render-shadows",
            feature = "particles"
        )),
        allow(unused_mut)
    )]
    let mut sources: Vec<(&'static str, Wgsl)> = vec![
        ("world", crate::render::shaders::WORLD_SHADER_SOURCE),
        ("sky", crate::render::shaders::SKY_SHADER_SOURCE),
        (
            "neon glow",
            crate::render::shaders::GLOW_SOURCE_SHADER_SOURCE,
        ),
    ];
    #[cfg(any(feature = "render-water", test))]
    sources.push(("water", crate::render::shaders::WATER_SHADER_SOURCE));
    #[cfg(feature = "particles")]
    sources.push((
        "particles",
        crate::render::particles::gpu_particles::GPU_PARTICLE_SIMULATE_SOURCE,
    ));
    #[cfg(feature = "render-gi")]
    sources.extend([
        (
            "gi voxelize",
            crate::render::shaders::GI_VOXELIZE_SHADER_SOURCE,
        ),
        ("gi light", crate::render::shaders::GI_LIGHT_SHADER_SOURCE),
        ("gi dump", crate::render::shaders::GI_DUMP_SHADER_SOURCE),
        ("gi trace", crate::render::shaders::GI_TRACE_SHADER_SOURCE),
    ]);
    #[cfg(feature = "render-shadows")]
    sources.push(("shadow", crate::render::shaders::SHADOW_SHADER_SOURCE));
    #[cfg(all(feature = "render-shadows", feature = "render-terrain"))]
    sources.push((
        "terrain shadow",
        crate::render::shaders::TERRAIN_SHADOW_SHADER_SOURCE,
    ));
    #[cfg(feature = "render-terrain")]
    sources.push((
        "terrain relief",
        crate::render::shaders::TERRAIN_RELIEF_SHADER_SOURCE,
    ));
    sources
        .into_iter()
        .map(|(name, source)| (name, source.get()))
        .collect()
}

#[cfg(test)]
mod tests {
    /// Every source this build assembles from its pieces parses and
    /// validates: a piece a module leaves out must not leave a name another
    /// piece reads undefined. Runs without a GPU, in whatever build runs it.
    #[test]
    fn every_assembled_source_validates() {
        let sources = super::assembled_sources();
        let mut failures = Vec::new();
        for (name, source) in sources {
            let module = match naga::front::wgsl::parse_str(source) {
                Ok(module) => module,
                Err(error) => {
                    failures.push(format!("{name}: {}", error.emit_to_string(source)));
                    continue;
                }
            };
            if let Err(error) = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            {
                failures.push(format!("{name}: {}", error.emit_to_string(source)));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
