use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use crate::render::pipelines::{create_static_world_pipeline, create_world_pipeline};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::WORLD_SHADER_SOURCE;
#[cfg(feature = "render-terrain")]
use crate::render::terrain::surface::create_terrain_opaque_pipeline;

pub(crate) mod off {
    pub(crate) const LOCAL_LIGHTS: u32 = 1 << 0;
    pub(crate) const AREA_LIGHTS: u32 = 1 << 1;
    pub(crate) const LIGHT_SHADOWS: u32 = 1 << 2;
    pub(crate) const LIGHT_TEXTURES: u32 = 1 << 3;
    pub(crate) const DECALS: u32 = 1 << 4;
    pub(crate) const REFLECTION_PROBES: u32 = 1 << 5;
    pub(crate) const IRRADIANCE_VOLUMES: u32 = 1 << 6;
    pub(crate) const SURFACE_LAYERS: u32 = 1 << 7;
    pub(crate) const TRANSMISSION: u32 = 1 << 8;
    pub(crate) const PACK_MATERIALS: u32 = 1 << 9;
    pub(crate) const WATERSIDE: u32 = 1 << 10;
    pub(crate) const CAUSTICS: u32 = 1 << 11;
    pub(crate) const CLOUD_SHADOWS: u32 = 1 << 12;
    pub(crate) const SUN_SHADOWS: u32 = 1 << 13;
    pub(crate) const DEBUG_VIEWS: u32 = 1 << 14;
    pub(crate) const REALISTIC_LIGHTING: u32 = 1 << 15;
    pub(crate) const CLASSIC_LIGHTING: u32 = 1 << 16;
    pub(crate) const LIGHT_GRID: u32 = 1 << 17;
    pub(crate) const OUTLINES: u32 = 1 << 18;
    pub(crate) const PHYSICAL_SKY: u32 = 1 << 19;
    pub(crate) const CLASSIC_SKY: u32 = 1 << 20;
    pub(crate) const AIR: u32 = 1 << 21;
    pub(crate) const DISTANCE_FOG: u32 = 1 << 22;
    pub(crate) const VOLUMETRIC_FOG: u32 = 1 << 23;
    pub(crate) const SURFACE_MAPS: u32 = 1 << 24;
    pub(crate) const ALPHA_MASK: u32 = 1 << 25;
    pub(crate) const MOTION_VECTORS: u32 = 1 << 26;
    pub(crate) const SCRIPT_MATERIALS: u32 = 1 << 27;
    pub(crate) const DYNAMIC_GI: u32 = 1 << 28;
    pub(crate) const WEATHER: u32 = 1 << 29;
    pub(crate) const SCREEN_GI: u32 = 1 << 30;
    pub(crate) const INLINE_GI: u32 = 1 << 31;
}

const SCREEN_FLAGS: u32 = {
    use crate::render::post::screen_space::*;
    SCREEN_DEPTH
        | SCREEN_OCCLUSION
        | SCREEN_INDIRECT
        | SCREEN_CONTACT_SHADOWS
        | SCREEN_REFLECTIONS
        | FRAME_SOFT_SHADOWS
        | FRAME_TRANSMISSION
        | FRAME_TRIPLANAR
        | FRAME_CLUSTERED_LIGHTS
        | FRAME_SOFT_SUN_SHADOWS
        | SCREEN_CLOUDS
        | SCREEN_PROBES
        | SCREEN_GI
        | FRAME_POINT_SHADOWS
        | FRAME_PROJECTED_SHADOWS
        | FRAME_LIGHT_TREE
};

const PER_DRAW: u32 = off::SURFACE_LAYERS
    | off::TRANSMISSION
    | off::PACK_MATERIALS
    | off::SURFACE_MAPS
    | off::ALPHA_MASK
    | off::SCRIPT_MATERIALS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct VariantKey {
    pub(crate) off: u32,
    pub(crate) screen_off: u32,
    pub(crate) family: Family,
    pub(crate) scripts: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    #[default]
    World,
    #[cfg(feature = "render-water")]
    Water,
    Pair(PairOf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PairOf {
    Fade { after_prepass: bool },
    Cards,
    Scene,
}

impl VariantKey {
    pub(crate) fn for_draw(self, needs: u32) -> Self {
        Self {
            off: (self.off & !PER_DRAW) | (needs & PER_DRAW) | forced_off().0,
            ..self
        }
        .without_unused_scripts()
    }

    fn without_unused_scripts(self) -> Self {
        Self {
            scripts: if self.off & off::SCRIPT_MATERIALS != 0 {
                0
            } else {
                self.scripts
            },
            ..self
        }
    }

    fn covers(self, key: Self) -> bool {
        self.family == key.family
            && self.off & !key.off == 0
            && self.screen_off & !key.screen_off == 0
            && (self.scripts == key.scripts || key.off & off::SCRIPT_MATERIALS != 0)
    }

    fn left_out(self) -> u32 {
        self.off.count_ones() + self.screen_off.count_ones()
    }

    pub(crate) fn without_screen_gi(self) -> Self {
        Self {
            off: (self.off | off::SCREEN_GI) & !off::INLINE_GI,
            screen_off: self.screen_off | crate::render::post::screen_space::SCREEN_GI,
            ..self
        }
    }

    pub(crate) fn without_local_lights(self) -> Self {
        use crate::render::post::screen_space::*;
        Self {
            off: self.off
                | off::LOCAL_LIGHTS
                | off::AREA_LIGHTS
                | off::LIGHT_SHADOWS
                | off::LIGHT_TEXTURES,
            screen_off: self.screen_off
                | FRAME_CLUSTERED_LIGHTS
                | FRAME_POINT_SHADOWS
                | FRAME_PROJECTED_SHADOWS
                | FRAME_LIGHT_TREE,
            ..self
        }
    }

    #[cfg(feature = "render-water")]
    pub(crate) fn water(self) -> Self {
        Self {
            off: (self.off & !off::CAUSTICS & !off::INLINE_GI) | off::SCREEN_GI,
            screen_off: self.screen_off | crate::render::post::screen_space::SCREEN_GI,
            family: Family::Water,
            scripts: 0,
        }
    }

    pub(crate) fn source(self) -> String {
        const OFF: &str = "const WORLD_OFF: u32 = 0u;";
        const SCREEN_OFF: &str = "const WORLD_SCREEN_OFF: u32 = 0u;";
        let source = match self.family {
            Family::World | Family::Pair(_) => WORLD_SHADER_SOURCE,
            #[cfg(feature = "render-water")]
            Family::Water => crate::render::shaders::WATER_SHADER_SOURCE,
        };
        let source = match crate::render::builtin_shaders::current() {
            Some(set) => set.resolve(std::borrow::Cow::Borrowed(source.get())),
            None => std::borrow::Cow::Borrowed(source.get()),
        };
        let source = source
            .replacen(OFF, &format!("const WORLD_OFF: u32 = {}u;", self.off), 1)
            .replacen(
                SCREEN_OFF,
                &format!("const WORLD_SCREEN_OFF: u32 = {}u;", self.screen_off),
                1,
            );
        match self.family {
            Family::World | Family::Pair(_) if self.scripts != 0 => {
                crate::render::materials::surface_shaders::with_scripts(&source, self.scripts)
            }
            _ => source,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LightFacts {
    pub(crate) area: bool,
    pub(crate) shadows: bool,
    pub(crate) point_shadows: bool,
    pub(crate) projected_shadows: bool,
    pub(crate) textures: bool,
    pub(crate) bounds: Option<([f32; 3], [f32; 3])>,
}

impl LightFacts {
    pub(crate) fn of(lights: &[crate::render::lighting::light_tree::GpuLocalLight]) -> Self {
        lights.iter().fold(Self::default(), |facts, light| {
            let slot = light.data[3][1];
            let pos = [light.data[0][0], light.data[0][1], light.data[0][2]];
            let mut reach = light.data[3][0].max(0.0);
            if light.data[0][3] > 1.5 {
                let axis_u = glam::Vec3::new(light.axis[0], light.axis[1], light.axis[2]).length();
                reach += axis_u + light.data[3][2].max(0.0);
            }
            let lo = [pos[0] - reach, pos[1] - reach, pos[2] - reach];
            let hi = [pos[0] + reach, pos[1] + reach, pos[2] + reach];
            let bounds = Some(match facts.bounds {
                None => (lo, hi),
                Some((a, b)) => (
                    [a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])],
                    [b[0].max(hi[0]), b[1].max(hi[1]), b[2].max(hi[2])],
                ),
            });
            Self {
                area: facts.area || light.data[0][3] > 1.5,
                shadows: facts.shadows || slot != 0.0,
                point_shadows: facts.point_shadows || slot > 0.0,
                projected_shadows: facts.projected_shadows || slot < 0.0,
                textures: facts.textures || light.extra[3] >= 0.5,
                bounds,
            }
        })
    }

    fn all_within_reach(self, eye: [f32; 3], max_reach: f32) -> bool {
        let Some((lo, hi)) = self.bounds else {
            return true;
        };
        let dx = (eye[0] - lo[0]).abs().max((eye[0] - hi[0]).abs());
        let dy = (eye[1] - lo[1]).abs().max((eye[1] - hi[1]).abs());
        let dz = (eye[2] - lo[2]).abs().max((eye[2] - hi[2]).abs());
        dx * dx + dy * dy + dz * dz <= max_reach * max_reach
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MaterialFacts {
    pub(crate) layers: bool,
    pub(crate) transmission: bool,
    pub(crate) pack: bool,
    pub(crate) script: bool,
}

impl Default for MaterialFacts {
    fn default() -> Self {
        Self {
            layers: true,
            transmission: true,
            pack: true,
            script: true,
        }
    }
}

impl MaterialFacts {
    pub(crate) const NONE: Self = Self {
        layers: false,
        transmission: false,
        pack: false,
        script: false,
    };

    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            layers: self.layers || other.layers,
            transmission: self.transmission || other.transmission,
            pack: self.pack || other.pack,
            script: self.script || other.script,
        }
    }

    pub(crate) fn off(self) -> u32 {
        let mut bits = 0;
        if !self.layers {
            bits |= off::SURFACE_LAYERS;
        }
        if !self.transmission {
            bits |= off::TRANSMISSION;
        }
        if !self.pack {
            bits |= off::PACK_MATERIALS;
        }
        if !self.script {
            bits |= off::SCRIPT_MATERIALS;
        }
        bits
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DrawNeeds {
    pub(crate) materials: Vec<u32>,
    pub(crate) surface_maps: bool,
    pub(crate) alpha_mask: bool,
}

fn meta_surface_maps(meta: [u32; 4]) -> bool {
    const SURFACE_APPEARANCE: u32 = 16;
    (meta[0] >> 1) & SURFACE_APPEARANCE != 0
}

fn meta_alpha_mask(meta: [u32; 4]) -> bool {
    let maps = meta[0] >> 1;
    const SURFACE_APPEARANCE: u32 = 16;
    (maps & SURFACE_APPEARANCE != 0) && (((maps >> 6) & 3) == 2)
}

impl DrawNeeds {
    pub(crate) fn of_meta(meta: [u32; 4]) -> Self {
        Self {
            materials: vec![meta[2]],
            surface_maps: meta_surface_maps(meta),
            alpha_mask: meta_alpha_mask(meta),
        }
    }

    pub(crate) fn class_of_meta(
        meta: [u32; 4],
        rows: &crate::render::materials::material_variants::MaterialRows,
    ) -> u32 {
        let mut bits = rows.row(meta[2]).facts().off();
        if !meta_surface_maps(meta) {
            bits |= off::SURFACE_MAPS;
        }
        if !meta_alpha_mask(meta) {
            bits |= off::ALPHA_MASK;
        }
        bits
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for material in &other.materials {
            if !self.materials.contains(material) {
                self.materials.push(*material);
            }
        }
        self.surface_maps |= other.surface_maps;
        self.alpha_mask |= other.alpha_mask;
    }

    pub(crate) fn off(
        &self,
        rows: &crate::render::materials::material_variants::MaterialRows,
    ) -> u32 {
        let facts = self
            .materials
            .iter()
            .fold(MaterialFacts::NONE, |facts, packed| {
                facts.union(rows.row(*packed).facts())
            });
        let mut bits = facts.off();
        if !self.surface_maps {
            bits |= off::SURFACE_MAPS;
        }
        if !self.alpha_mask {
            bits |= off::ALPHA_MASK;
        }
        bits
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SceneFacts {
    pub(crate) lights: LightFacts,
    pub(crate) decals: bool,
    pub(crate) reflection_probes: bool,
    pub(crate) irradiance_volumes: bool,
    pub(crate) materials: MaterialFacts,
    pub(crate) scripts: u64,
}

impl Default for SceneFacts {
    fn default() -> Self {
        Self {
            lights: LightFacts {
                area: true,
                shadows: true,
                point_shadows: true,
                projected_shadows: true,
                textures: true,
                bounds: None,
            },
            decals: true,
            reflection_probes: true,
            irradiance_volumes: true,
            materials: MaterialFacts::default(),
            scripts: 0,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FrameFacts {
    pub(crate) camera: crate::render::uniforms::CameraUniforms,
    pub(crate) physical_sky: bool,
    pub(crate) volumetric_fog: bool,
    pub(crate) cloud_shadows: bool,
    pub(crate) dynamic_gi: bool,
    pub(crate) waterside: bool,
}

impl Default for FrameFacts {
    fn default() -> Self {
        Self {
            camera: bytemuck::Zeroable::zeroed(),
            physical_sky: false,
            volumetric_fog: false,
            cloud_shadows: false,
            dynamic_gi: false,
            waterside: false,
        }
    }
}

fn static_off() -> u32 {
    let absent = crate::render::modules::ABSENT_OFF;
    if crate::render::multisample::scene_multisampled() {
        off::MOTION_VECTORS | absent
    } else {
        absent
    }
}

pub(crate) fn frame_key(frame: &FrameFacts, scene: &SceneFacts) -> VariantKey {
    let camera = &frame.camera;
    let mut bits = static_off();
    let mut set = |condition: bool, bit: u32| {
        if condition {
            bits |= bit;
        }
    };
    let local_lights = camera.local_meta[0] > 0.0;
    set(!local_lights, off::LOCAL_LIGHTS);
    set(!local_lights || !scene.lights.area, off::AREA_LIGHTS);
    set(!local_lights || !scene.lights.shadows, off::LIGHT_SHADOWS);
    set(!local_lights || !scene.lights.textures, off::LIGHT_TEXTURES);
    set(!scene.decals, off::DECALS);
    set(!scene.reflection_probes, off::REFLECTION_PROBES);
    set(!scene.irradiance_volumes, off::IRRADIANCE_VOLUMES);
    set(
        camera.submerged_water[1] * camera.submerged_water[3] <= 0.0,
        off::CAUSTICS,
    );
    set(!frame.waterside, off::WATERSIDE);
    set(!frame.cloud_shadows, off::CLOUD_SHADOWS);
    let sun_dark =
        camera.key_color[0] <= 0.0 && camera.key_color[1] <= 0.0 && camera.key_color[2] <= 0.0;
    let debug_off = camera.local_meta[3] as u32 == 0;
    set(
        camera.ambient[3] < 0.5 || (sun_dark && debug_off),
        off::SUN_SHADOWS,
    );
    set(debug_off, off::DEBUG_VIEWS);
    let realistic = camera.lighting_params[0] > 0.5;
    set(!realistic, off::REALISTIC_LIGHTING);
    set(realistic, off::CLASSIC_LIGHTING);
    set(camera.light_grid_size[3] < 0.5, off::LIGHT_GRID);
    set(camera.fog_params[3] <= 0.5, off::OUTLINES);
    set(!frame.physical_sky, off::PHYSICAL_SKY);
    set(frame.physical_sky, off::CLASSIC_SKY);
    let air = camera.atmosphere_params[0] > 0.0;
    set(!air, off::AIR);
    set(air, off::DISTANCE_FOG);
    set(!frame.volumetric_fog, off::VOLUMETRIC_FOG);
    set(!frame.dynamic_gi, off::DYNAMIC_GI);
    let screen = camera.screen_space[0] as u32;
    let screen_gi = frame.dynamic_gi
        && debug_off
        && (screen & crate::render::post::screen_space::SCREEN_GI) != 0;
    set(!screen_gi, off::SCREEN_GI);
    set(screen_gi, off::INLINE_GI);
    set(
        camera.weather[0] <= 0.0 && camera.weather[1] <= 0.0 && camera.effects[0] <= 0.0,
        off::WEATHER,
    );
    bits |= scene.materials.off();
    let (forced, forced_screen) = forced_off();
    bits |= forced;
    let mut screen_mask = screen;
    {
        use crate::render::post::screen_space::*;
        if local_lights && scene.lights.point_shadows {
            screen_mask |= FRAME_POINT_SHADOWS;
        }
        if local_lights && scene.lights.projected_shadows {
            screen_mask |= FRAME_PROJECTED_SHADOWS;
        }
        let clustered = (screen & FRAME_CLUSTERED_LIGHTS) != 0;
        let light_count = camera.local_meta[0].max(0.0) as u32;
        let eye = [
            camera.camera_pos[0],
            camera.camera_pos[1],
            camera.camera_pos[2],
        ];
        let needs_tree = local_lights
            && (!clustered || light_count > 128 || !scene.lights.all_within_reach(eye, 550.0));
        if needs_tree {
            screen_mask |= FRAME_LIGHT_TREE;
        }
    }
    VariantKey {
        off: bits,
        screen_off: (!screen_mask & SCREEN_FLAGS) | forced_screen,
        family: Family::World,
        scripts: scene.scripts,
    }
    .without_unused_scripts()
}

fn forced_off() -> (u32, u32) {
    static FORCED: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let value = asterune_env::WORLD_FORCE_OFF.string().unwrap_or_default();
        let mut parts = value
            .split(',')
            .map(|part| part.trim().parse::<u32>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0) & SCREEN_FLAGS,
        )
    })
}

pub(crate) fn base_key() -> VariantKey {
    VariantKey {
        off: static_off(),
        screen_off: 0,
        family: Family::World,
        scripts: 0,
    }
}

#[derive(Clone)]
enum Built {
    World(WorldPipelines),
    #[cfg(feature = "render-water")]
    Water(crate::render::terrain::water::WaterPipelines),
    Pair([wgpu::RenderPipeline; 2]),
}

#[derive(Clone)]
pub(crate) struct WorldPipelines {
    pub(crate) dynamic: wgpu::RenderPipeline,
    pub(crate) static_world: wgpu::RenderPipeline,
    pub(crate) moving_world: wgpu::RenderPipeline,
    #[cfg(feature = "render-terrain")]
    pub(crate) terrain: Option<[wgpu::RenderPipeline; 2]>,
    #[cfg(feature = "render-terrain")]
    pub(crate) terrain_after_prepass: Option<[wgpu::RenderPipeline; 2]>,
    pub(crate) transparent: wgpu::RenderPipeline,
    pub(crate) oit_transparent: Option<wgpu::RenderPipeline>,
    pub(crate) after_prepass: [wgpu::RenderPipeline; 3],
}

impl WorldPipelines {
    pub(crate) fn dynamic_for(&self, after_prepass: bool) -> &wgpu::RenderPipeline {
        if after_prepass {
            &self.after_prepass[0]
        } else {
            &self.dynamic
        }
    }

    pub(crate) fn static_for(&self, after_prepass: bool) -> &wgpu::RenderPipeline {
        if after_prepass {
            &self.after_prepass[1]
        } else {
            &self.static_world
        }
    }

    pub(crate) fn moving_for(&self, after_prepass: bool) -> &wgpu::RenderPipeline {
        if after_prepass {
            &self.after_prepass[2]
        } else {
            &self.moving_world
        }
    }

    #[cfg(feature = "render-terrain")]
    pub(crate) fn terrain_for(&self, after_prepass: bool) -> Option<&[wgpu::RenderPipeline; 2]> {
        if after_prepass {
            self.terrain_after_prepass.as_ref()
        } else {
            self.terrain.as_ref()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Dynamic,
    Static,
    Moving,
    #[cfg(feature = "render-terrain")]
    Terrain {
        relief: bool,
        after_prepass: bool,
    },
    Transparent,
    OitTransparent,
    AfterPrepass(AfterPrepass),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AfterPrepass {
    Dynamic,
    Static,
    Moving,
}

fn variant_compile_threads() -> usize {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return 1;
    }
    asterune_platform::thread::available_parallelism().map_or(1, |cores| (cores.get() / 4).max(1))
}

#[derive(Clone)]
pub(crate) struct VariantBuilder {
    pub(crate) device: wgpu::Device,
    pub(crate) world_layout: wgpu::PipelineLayout,
    #[cfg(feature = "render-terrain")]
    pub(crate) terrain_layout: wgpu::PipelineLayout,
    #[cfg(feature = "render-water")]
    pub(crate) water_layouts: crate::render::terrain::water::WaterLayouts,
    #[cfg(feature = "render-water")]
    pub(crate) water_format: wgpu::TextureFormat,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) pipeline_cache:
        Option<std::sync::Arc<crate::render::gfx::pipeline_cache::PipelineCacheFile>>,
}

impl VariantBuilder {
    pub(crate) fn build_from(
        &self,
        module: &wgpu::ShaderModule,
        oit: bool,
        with_terrain: bool,
    ) -> WorldPipelines {
        let mut stages = vec![Stage::Dynamic, Stage::Static, Stage::Moving];
        #[cfg(feature = "render-terrain")]
        if with_terrain {
            stages.extend([
                Stage::Terrain {
                    relief: false,
                    after_prepass: false,
                },
                Stage::Terrain {
                    relief: true,
                    after_prepass: false,
                },
                Stage::Terrain {
                    relief: false,
                    after_prepass: true,
                },
                Stage::Terrain {
                    relief: true,
                    after_prepass: true,
                },
            ]);
        }
        #[cfg(not(feature = "render-terrain"))]
        let _ = with_terrain;
        stages.extend([
            Stage::Transparent,
            Stage::AfterPrepass(AfterPrepass::Dynamic),
            Stage::AfterPrepass(AfterPrepass::Static),
            Stage::AfterPrepass(AfterPrepass::Moving),
        ]);
        if oit {
            stages.push(Stage::OitTransparent);
        }
        let built = crate::render::gfx::pipeline_cache::build_limited(
            &stages,
            variant_compile_threads(),
            |stage| self.pipeline(module, *stage),
        );
        let mut built = built.into_iter();
        let mut next = || built.next().expect("one pipeline per stage");
        WorldPipelines {
            dynamic: next(),
            static_world: next(),
            moving_world: next(),
            #[cfg(feature = "render-terrain")]
            terrain: with_terrain.then(|| [next(), next()]),
            #[cfg(feature = "render-terrain")]
            terrain_after_prepass: with_terrain.then(|| [next(), next()]),
            transparent: next(),
            after_prepass: [next(), next(), next()],
            oit_transparent: oit.then(&mut next),
        }
    }

    fn pipeline(&self, module: &wgpu::ShaderModule, stage: Stage) -> wgpu::RenderPipeline {
        let (device, layout) = (&self.device, &self.world_layout);
        match stage {
            Stage::Dynamic => create_world_pipeline(device, layout, module, HDR_FORMAT, false),
            Stage::Static => create_static_world_pipeline(device, layout, module, HDR_FORMAT),
            Stage::Moving => crate::render::pipelines::create_moving_world_pipeline(
                device, layout, module, HDR_FORMAT,
            ),
            #[cfg(feature = "render-terrain")]
            Stage::Terrain {
                relief,
                after_prepass,
            } => create_terrain_opaque_pipeline(
                device,
                &self.terrain_layout,
                module,
                relief,
                after_prepass,
            ),
            Stage::Transparent => create_world_pipeline(device, layout, module, HDR_FORMAT, true),
            Stage::OitTransparent => {
                crate::render::translucency::oit::create_oit_mesh_pipeline(device, layout, module)
            }
            Stage::AfterPrepass(AfterPrepass::Dynamic) => {
                crate::render::pipelines::create_world_pipeline_after_prepass(
                    device, layout, module, HDR_FORMAT,
                )
            }
            Stage::AfterPrepass(instanced) => {
                crate::render::pipelines::create_instanced_world_pipeline_after_prepass(
                    device,
                    layout,
                    module,
                    HDR_FORMAT,
                    instanced == AfterPrepass::Moving,
                )
            }
        }
    }

    fn build(&self, key: VariantKey) -> Result<Built, String> {
        let source = key.source();
        if key.scripts != 0 || crate::render::builtin_shaders::current().is_some() {
            let module = naga::front::wgsl::parse_str(&source)
                .map_err(|error| error.emit_to_string(&source))?;
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .map_err(|error| format!("{error:?}"))?;
        }
        let module = crate::render::builtin_shaders::create_module(
            &self.device,
            wgpu::ShaderModuleDescriptor {
                label: Some("world_shader_variant"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            },
            key.scripts == 0,
        );
        Ok(match key.family {
            Family::World => {
                const TERRAIN_UNNEEDED: u32 = off::SURFACE_MAPS | off::ALPHA_MASK;
                let with_terrain =
                    key.scripts == 0 && (key.off & TERRAIN_UNNEEDED) == TERRAIN_UNNEEDED;
                Built::World(self.build_from(
                    &module,
                    key.scripts != 0 || (key.off & off::SCREEN_GI) != 0,
                    with_terrain,
                ))
            }
            #[cfg(feature = "render-water")]
            Family::Water => Built::Water(crate::render::terrain::water::create_water_pipelines(
                &self.device,
                &self.water_layouts,
                &module,
                self.water_format,
            )),
            Family::Pair(PairOf::Fade { after_prepass }) => {
                Built::Pair(["fs_fade", "fs_fade_out"].map(|fragment| {
                    crate::render::pipelines::create_fade_pipeline(
                        &self.device,
                        &self.world_layout,
                        &module,
                        fragment,
                        after_prepass,
                    )
                }))
            }
            Family::Pair(PairOf::Scene) => Built::Pair([true, false].map(|write_depth| {
                crate::render::pipelines::create_scene_world_pipeline(
                    &self.device,
                    &self.world_layout,
                    &module,
                    HDR_FORMAT,
                    write_depth,
                )
            })),
            Family::Pair(PairOf::Cards) => {
                Built::Pair(crate::render::geometry::impostors::create_card_pipelines(
                    &self.device,
                    &self.world_layout,
                    &module,
                ))
            }
        })
    }
}

enum Job {
    Build(VariantKey),
    SaveCache,
}

const KEPT: usize = 24;

const STALE_FRAMES: u64 = 600;

const MOST_KEPT: usize = 96;

const SETTLE_FRAMES: u32 = if cfg!(any(target_os = "android", target_os = "ios")) {
    20
} else {
    4
};

const FORGET_FRAMES: u64 = 20;

#[derive(Default)]
struct Asked {
    frame: u64,
    keys: HashMap<VariantKey, u64>,
}

fn next_to_build(queued: &mut Vec<VariantKey>, asked: &mut Asked) -> Option<VariantKey> {
    let frame = asked.frame;
    asked
        .keys
        .retain(|key, last| !queued.contains(key) || frame.saturating_sub(*last) < FORGET_FRAMES);
    queued.retain(|key| asked.keys.contains_key(key));
    let next = (0..queued.len()).min_by_key(|index| queued[*index].left_out())?;
    Some(queued.remove(next))
}

fn lock(asked: &std::sync::Mutex<Asked>) -> std::sync::MutexGuard<'_, Asked> {
    asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn stand_in(
    ready: impl Iterator<Item = VariantKey> + Clone,
    key: VariantKey,
) -> Option<VariantKey> {
    ready
        .clone()
        .filter(|ready| ready.covers(key))
        .max_by_key(|ready| (ready.left_out(), ready.off, ready.screen_off))
        .or_else(|| scripted_stand_in(ready, key))
}

const NEVER_MISSING: u32 = off::REALISTIC_LIGHTING
    | off::CLASSIC_LIGHTING
    | off::PHYSICAL_SKY
    | off::CLASSIC_SKY
    | off::DEBUG_VIEWS;

fn scripted_stand_in(
    ready: impl Iterator<Item = VariantKey>,
    key: VariantKey,
) -> Option<VariantKey> {
    if key.scripts == 0 {
        return None;
    }
    let missing = |ready: VariantKey| {
        (ready.off & !key.off).count_ones() + (ready.screen_off & !key.screen_off).count_ones()
    };
    ready
        .filter(|ready| {
            ready.family == key.family
                && ready.off & !key.off & (NEVER_MISSING | off::SCRIPT_MATERIALS) == 0
        })
        .filter_map(|ready| {
            let shared =
                crate::render::materials::surface_shaders::shared(ready.scripts, key.scripts)?;
            Some((ready, shared))
        })
        .max_by_key(|(ready, shared)| {
            (
                *shared,
                std::cmp::Reverse(missing(*ready)),
                ready.off,
                ready.screen_off,
            )
        })
        .map(|(ready, _)| ready)
}

type Waiting = HashMap<VariantKey, (u32, u64)>;

fn settle(waiting: &mut Waiting, key: VariantKey, now: u64) -> bool {
    let (frames, last) = waiting.entry(key).or_insert((0, now));
    if *last != now || *frames == 0 {
        *frames += 1;
        *last = now;
    }
    let settled = *frames >= SETTLE_FRAMES;
    if settled {
        waiting.remove(&key);
    }
    settled
}

fn forget_unasked(waiting: &mut Waiting, now: u64) {
    waiting.retain(|_, (_, last)| now - *last < FORGET_FRAMES);
}

pub(crate) struct WorldVariants {
    base: VariantKey,
    ready: RefCell<HashMap<VariantKey, (Built, u64)>>,
    asked: std::sync::Arc<std::sync::Mutex<Asked>>,
    failed: RefCell<HashSet<VariantKey>>,
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<(
        VariantKey,
        Result<Built, String>,
        asterune_platform::time::Duration,
    )>,
    worker: Option<asterune_platform::thread::JoinHandle<()>>,
    closing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    frame: Cell<FrameFacts>,
    waiting: RefCell<Waiting>,
    frames: Cell<u64>,
    pub(crate) scene: Cell<SceneFacts>,
    enabled: bool,
    sync: Option<VariantBuilder>,
    #[cfg(target_family = "wasm")]
    page: Option<RefCell<PageBuilds>>,
    #[cfg(test)]
    builder: VariantBuilder,
}

#[cfg(target_family = "wasm")]
struct PageBuilds {
    builder: VariantBuilder,
    queue: mpsc::Receiver<Job>,
    results: mpsc::Sender<(
        VariantKey,
        Result<Built, String>,
        asterune_platform::time::Duration,
    )>,
    queued: Vec<VariantKey>,
    compiling: Option<Compiling>,
}

#[cfg(target_family = "wasm")]
struct Compiling {
    key: VariantKey,
    built: Result<Built, String>,
    asked: u32,
    started: asterune_platform::time::Instant,
}

impl Drop for WorldVariants {
    fn drop(&mut self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.jobs = mpsc::channel().0;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl WorldVariants {
    pub(crate) fn new(builder: VariantBuilder) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let (results, done) = mpsc::channel();
        let mode = asterune_env::WORLD_VARIANTS.string().unwrap_or_default();
        let enabled = !matches!(mode.as_str(), "0" | "off");
        let sync = (mode == "sync").then(|| builder.clone());
        #[cfg(test)]
        let kept = builder.clone();
        let closing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let asked = std::sync::Arc::<std::sync::Mutex<Asked>>::default();
        #[cfg(target_family = "wasm")]
        let page = (enabled && sync.is_none()).then(|| {
            RefCell::new(PageBuilds {
                builder,
                queue,
                results,
                queued: Vec::new(),
                compiling: None,
            })
        });
        #[cfg(target_family = "wasm")]
        let worker = None;
        #[cfg(not(target_family = "wasm"))]
        let worker = if enabled && sync.is_none() {
            let shaders = crate::render::builtin_shaders::current();
            let stop = std::sync::Arc::clone(&closing);
            let wanted = std::sync::Arc::clone(&asked);
            asterune_platform::thread::Builder::new()
                .name("world-variants".into())
                .stack_size(32 << 20)
                .spawn(move || {
                    crate::render::builtin_shaders::install_current(shaders);
                    let cache = builder.pipeline_cache.as_ref();
                    let _cached =
                        crate::render::gfx::pipeline_cache::scoped(cache.map(|file| &file.cache));
                    let mut queued = Vec::new();
                    let mut unsaved = false;
                    let take = |job, queued: &mut Vec<VariantKey>, unsaved: &mut bool| match job {
                        Job::Build(key) => queued.push(key),
                        Job::SaveCache => *unsaved = true,
                    };
                    loop {
                        for job in queue.try_iter() {
                            take(job, &mut queued, &mut unsaved);
                        }
                        if stop.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        let next = next_to_build(&mut queued, &mut lock(&wanted));
                        let Some(key) = next else {
                            if std::mem::take(&mut unsaved) {
                                cache.inspect(|file| file.save());
                            }
                            match queue.recv() {
                                Ok(job) => take(job, &mut queued, &mut unsaved),
                                Err(_) => break,
                            }
                            continue;
                        };
                        let started = asterune_platform::time::Instant::now();
                        let built = builder.build(key);
                        unsaved = true;
                        if results.send((key, built, started.elapsed())).is_err() {
                            break;
                        }
                    }
                    if unsaved {
                        cache.inspect(|file| file.save());
                    }
                })
                .ok()
        } else {
            None
        };
        Self {
            base: base_key(),
            ready: RefCell::default(),
            asked,
            failed: RefCell::default(),
            jobs,
            done,
            worker,
            closing,
            frame: Cell::default(),
            waiting: RefCell::default(),
            frames: Cell::new(0),
            scene: Cell::default(),
            enabled,
            sync,
            #[cfg(target_family = "wasm")]
            page,
            #[cfg(test)]
            builder: kept,
        }
    }

    #[cfg(test)]
    pub(crate) fn build_synchronously(&mut self) {
        self.enabled = true;
        self.sync = Some(self.builder.clone());
    }

    #[cfg(test)]
    pub(crate) fn stop_building(&mut self) {
        self.sync = None;
        self.jobs = mpsc::channel().0;
    }

    pub(crate) fn save_pipeline_cache(&self) {
        let _ = self.jobs.send(Job::SaveCache);
    }

    pub(crate) fn fog_in_view(&self) -> bool {
        self.frame.get().volumetric_fog
    }

    pub(crate) fn set_frame(&self, frame: FrameFacts) {
        self.collect();
        self.frame.set(frame);
        let now = self.frames.get() + 1;
        self.frames.set(now);
        forget_unasked(&mut self.waiting.borrow_mut(), now);
        let mut asked = lock(&self.asked);
        asked.frame = now;
        let pending = if self.enabled {
            self.waiting.borrow().len() + asked.keys.len()
        } else {
            0
        };
        crate::render::shader_reports::set_pending(pending as u32);
    }

    pub(crate) fn update_scene(&self, change: impl FnOnce(&mut SceneFacts)) {
        let mut scene = self.scene.get();
        change(&mut scene);
        self.scene.set(scene);
    }

    pub(crate) fn frame_key(&self) -> VariantKey {
        frame_key(&self.frame.get(), &self.scene.get())
    }

    pub(crate) fn local_lights_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        self.scene.get().lights.bounds
    }

    pub(crate) fn resolve_key(
        &self,
        frame: VariantKey,
        needs: &DrawNeeds,
        rows: &crate::render::materials::material_variants::MaterialRows,
    ) -> Option<VariantKey> {
        let key = frame.for_draw(needs.off(rows));
        if self.touch_key(key) {
            return Some(key);
        }
        let _ = self.touch_key(frame);
        self.standing_in_key(key)
    }

    pub(crate) fn pipeline_for<R>(
        &self,
        key: VariantKey,
        pick: impl FnOnce(&WorldPipelines) -> R,
    ) -> Option<R> {
        let ready = self.ready.borrow();
        match ready.get(&key) {
            Some((Built::World(pipelines), _)) => Some(pick(pipelines)),
            _ => None,
        }
    }

    fn touch_key(&self, key: VariantKey) -> bool {
        if !self.enabled
            || (key.off == self.base.off
                && key.screen_off == self.base.screen_off
                && key.scripts == self.base.scripts)
        {
            return false;
        }
        if let Some((_, last)) = self.ready.borrow_mut().get_mut(&key) {
            *last = self.frames.get();
            return true;
        }
        if self.failed.borrow().contains(&key) {
            return false;
        }
        if let Some(builder) = &self.sync {
            let started = asterune_platform::time::Instant::now();
            self.done_now(key, builder.build(key), started.elapsed());
            return self.ready.borrow().contains_key(&key);
        }
        let now = self.frames.get();
        let mut asked = lock(&self.asked);
        if let Some(last) = asked.keys.get_mut(&key) {
            *last = now;
        } else if settle(&mut self.waiting.borrow_mut(), key, now) {
            asked.keys.insert(key, now);
            let _ = self.jobs.send(Job::Build(key));
        }
        false
    }

    fn standing_in_key(&self, key: VariantKey) -> Option<VariantKey> {
        let mut ready = self.ready.borrow_mut();
        let found = stand_in(ready.keys().copied(), key)?;
        let (built, last) = ready.get_mut(&found)?;
        *last = self.frames.get();
        match built {
            Built::World(_) => Some(found),
            _ => None,
        }
    }

    pub(crate) fn for_draw(
        &self,
        frame: VariantKey,
        needs: &DrawNeeds,
        rows: &crate::render::materials::material_variants::MaterialRows,
    ) -> Option<(VariantKey, WorldPipelines)> {
        let key = frame.for_draw(needs.off(rows));
        if let Some(pipelines) = self.pipelines(key) {
            return Some((key, pipelines));
        }
        self.pipelines(frame);
        match self.standing_in(key)? {
            (key, Built::World(pipelines)) => Some((key, pipelines)),
            _ => None,
        }
    }

    fn standing_in(&self, key: VariantKey) -> Option<(VariantKey, Built)> {
        let mut ready = self.ready.borrow_mut();
        let found = stand_in(ready.keys().copied(), key)?;
        let (built, last) = ready.get_mut(&found)?;
        *last = self.frames.get();
        Some((found, built.clone()))
    }

    pub(crate) fn pipelines(&self, key: VariantKey) -> Option<WorldPipelines> {
        match self.built(key)? {
            Built::World(pipelines) => Some(pipelines),
            _ => None,
        }
    }

    #[cfg(feature = "render-water")]
    pub(crate) fn water_for(
        &self,
        frame_key: VariantKey,
    ) -> Option<crate::render::terrain::water::WaterPipelines> {
        let key = frame_key.water();
        let built = self
            .built(key)
            .or_else(|| self.standing_in(key).map(|(_, built)| built));
        match built? {
            Built::Water(pipelines) => Some(pipelines),
            _ => None,
        }
    }

    pub(crate) fn pair(
        &self,
        of: PairOf,
        frame: VariantKey,
        needs: &DrawNeeds,
        rows: &crate::render::materials::material_variants::MaterialRows,
    ) -> Option<[wgpu::RenderPipeline; 2]> {
        let key = VariantKey {
            family: Family::Pair(of),
            ..frame.for_draw(needs.off(rows))
        };
        let built = self
            .built(key)
            .or_else(|| self.standing_in(key).map(|(_, built)| built));
        match built? {
            Built::Pair(pipelines) => Some(pipelines),
            _ => None,
        }
    }

    fn built(&self, key: VariantKey) -> Option<Built> {
        if !self.enabled
            || (key.off == self.base.off
                && key.screen_off == self.base.screen_off
                && key.scripts == self.base.scripts)
        {
            return None;
        }
        if let Some((pipelines, last)) = self.ready.borrow_mut().get_mut(&key) {
            *last = self.frames.get();
            return Some(pipelines.clone());
        }
        if self.failed.borrow().contains(&key) {
            return None;
        }
        if let Some(builder) = &self.sync {
            let started = asterune_platform::time::Instant::now();
            self.done_now(key, builder.build(key), started.elapsed());
            return self
                .ready
                .borrow()
                .get(&key)
                .map(|(pipelines, _)| pipelines.clone());
        }
        let now = self.frames.get();
        let mut asked = lock(&self.asked);
        if let Some(last) = asked.keys.get_mut(&key) {
            *last = now;
        } else if settle(&mut self.waiting.borrow_mut(), key, now) {
            asked.keys.insert(key, now);
            let _ = self.jobs.send(Job::Build(key));
        }
        None
    }

    #[cfg(target_family = "wasm")]
    fn build_in_page(&self) {
        use crate::render::gfx::page_pipelines;
        let Some(page) = &self.page else { return };
        let mut page = page.borrow_mut();
        let ready = |one: &mut Compiling| page_pipelines::ready(one.asked);
        if let Some(done) = page.compiling.take_if(ready) {
            let took = done.started.elapsed();
            let _ = page.results.send((done.key, done.built, took));
        }
        if page.compiling.is_some() {
            return;
        }
        while let Ok(job) = page.queue.try_recv() {
            if let Job::Build(key) = job {
                page.queued.push(key);
            }
        }
        let next = next_to_build(&mut page.queued, &mut lock(&self.asked));
        if let Some(key) = next {
            let started = asterune_platform::time::Instant::now();
            let built = page.builder.build(key);
            page.compiling = Some(Compiling {
                key,
                built,
                asked: page_pipelines::asked(),
                started,
            });
        }
    }

    fn collect(&self) {
        #[cfg(target_family = "wasm")]
        self.build_in_page();
        while let Ok((key, result, took)) = self.done.try_recv() {
            self.done_now(key, result, took);
        }
    }

    fn done_now(
        &self,
        key: VariantKey,
        result: Result<Built, String>,
        took: asterune_platform::time::Duration,
    ) {
        lock(&self.asked).keys.remove(&key);
        match result {
            Ok(pipelines) => {
                tracing::debug!(
                    "{:?} shader variant {:#x}/{:#x} compiled in {} ms",
                    key.family,
                    key.off,
                    key.screen_off,
                    took.as_millis()
                );
                let mut ready = self.ready.borrow_mut();
                let now = self.frames.get();
                if ready.len() >= KEPT
                    && let Some((oldest, last)) = ready
                        .iter()
                        .min_by_key(|(_, (_, last))| *last)
                        .map(|(key, (_, last))| (*key, *last))
                    && (now.saturating_sub(last) > STALE_FRAMES || ready.len() >= MOST_KEPT)
                {
                    ready.remove(&oldest);
                }
                ready.insert(key, (pipelines, now));
            }
            Err(error) => {
                tracing::error!("World shader variant {key:?} failed: {error}");
                self.failed.borrow_mut().insert(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wgsl_constant(name: &str) -> u32 {
        let source = crate::render::shaders::CAMERA_UNIFORMS_SOURCE;
        let line = source
            .lines()
            .find(|line| line.starts_with(&format!("const {name}: u32 = ")))
            .unwrap_or_else(|| panic!("camera_uniforms.wgsl declares {name}"));
        line.rsplit(' ')
            .next()
            .and_then(|value| value.trim_end_matches("u;").parse().ok())
            .unwrap_or_else(|| panic!("{line} is a u32 constant"))
    }

    const BITS: &[(&str, u32)] = &[
        ("OFF_LOCAL_LIGHTS", off::LOCAL_LIGHTS),
        ("OFF_AREA_LIGHTS", off::AREA_LIGHTS),
        ("OFF_LIGHT_SHADOWS", off::LIGHT_SHADOWS),
        ("OFF_LIGHT_TEXTURES", off::LIGHT_TEXTURES),
        ("OFF_DECALS", off::DECALS),
        ("OFF_REFLECTION_PROBES", off::REFLECTION_PROBES),
        ("OFF_IRRADIANCE_VOLUMES", off::IRRADIANCE_VOLUMES),
        ("OFF_SURFACE_LAYERS", off::SURFACE_LAYERS),
        ("OFF_TRANSMISSION", off::TRANSMISSION),
        ("OFF_PACK_MATERIALS", off::PACK_MATERIALS),
        ("OFF_WATERSIDE", off::WATERSIDE),
        ("OFF_CAUSTICS", off::CAUSTICS),
        ("OFF_CLOUD_SHADOWS", off::CLOUD_SHADOWS),
        ("OFF_SUN_SHADOWS", off::SUN_SHADOWS),
        ("OFF_DEBUG_VIEWS", off::DEBUG_VIEWS),
        ("OFF_REALISTIC_LIGHTING", off::REALISTIC_LIGHTING),
        ("OFF_CLASSIC_LIGHTING", off::CLASSIC_LIGHTING),
        ("OFF_LIGHT_GRID", off::LIGHT_GRID),
        ("OFF_OUTLINES", off::OUTLINES),
        ("OFF_PHYSICAL_SKY", off::PHYSICAL_SKY),
        ("OFF_CLASSIC_SKY", off::CLASSIC_SKY),
        ("OFF_AIR", off::AIR),
        ("OFF_DISTANCE_FOG", off::DISTANCE_FOG),
        ("OFF_VOLUMETRIC_FOG", off::VOLUMETRIC_FOG),
        ("OFF_SURFACE_MAPS", off::SURFACE_MAPS),
        ("OFF_ALPHA_MASK", off::ALPHA_MASK),
        ("OFF_MOTION_VECTORS", off::MOTION_VECTORS),
        ("OFF_SCRIPT_MATERIALS", off::SCRIPT_MATERIALS),
        ("OFF_DYNAMIC_GI", off::DYNAMIC_GI),
        ("OFF_WEATHER", off::WEATHER),
    ];

    #[test]
    #[ignore]
    fn variant_shader_stats() {
        let source = crate::render::shaders::WORLD_SHADER_SOURCE.get();
        let Ok(gfx) = crate::render::gfx::Gfx::new_offscreen(16, 16) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let builder = &gfx.world_variants.builder;
        let keys = std::env::var("VSTAT_KEYS").unwrap_or_else(|_| "0,0".into());
        for key in keys.split(';').filter(|key| !key.is_empty()) {
            let (off, screen_off) = key.split_once(',').unwrap_or((key, "0"));
            let variant = source
                .replacen(
                    "const WORLD_OFF: u32 = 0u;",
                    &format!("const WORLD_OFF: u32 = {off}u;"),
                    1,
                )
                .replacen(
                    "const WORLD_SCREEN_OFF: u32 = 0u;",
                    &format!("const WORLD_SCREEN_OFF: u32 = {screen_off}u;"),
                    1,
                );
            let module = crate::render::builtin_shaders::module(
                &builder.device,
                "variant_shader_stats",
                variant,
            );
            eprintln!("VSTAT {off},{screen_off}");
            create_static_world_pipeline(
                &builder.device,
                &builder.world_layout,
                &module,
                HDR_FORMAT,
            );
        }
    }

    fn frames_to_settle(every: u64) -> Option<u64> {
        let key = base_key();
        let mut waiting = Waiting::new();
        for now in 1..=every * u64::from(SETTLE_FRAMES) {
            forget_unasked(&mut waiting, now);
            if now % every == 0 && settle(&mut waiting, key, now) {
                return Some(now);
            }
        }
        None
    }

    #[test]
    fn variant_settles_after_configured_frame_count() {
        assert_eq!(frames_to_settle(1), Some(u64::from(SETTLE_FRAMES)));
    }

    #[test]
    fn infrequent_variant_requests_eventually_compile() {
        assert_eq!(frames_to_settle(5), Some(5 * u64::from(SETTLE_FRAMES)));
    }

    #[test]
    fn unrequested_key_expires_after_forget_frames() {
        let key = base_key();
        let mut waiting = Waiting::new();
        settle(&mut waiting, key, 1);
        forget_unasked(&mut waiting, 1 + FORGET_FRAMES);
        assert!(waiting.is_empty());
    }

    fn leaving_out(off: u32) -> VariantKey {
        VariantKey {
            off,
            ..VariantKey::default()
        }
    }

    #[test]
    fn broadest_queued_variant_compiles_first() {
        let frame = leaving_out(off::DECALS);
        let draw = leaving_out(off::DECALS | off::SURFACE_MAPS | off::ALPHA_MASK);
        let mut queued = vec![draw, frame];
        let mut asked = Asked {
            frame: 10,
            keys: HashMap::from([(draw, 10), (frame, 9)]),
        };
        assert_eq!(next_to_build(&mut queued, &mut asked), Some(frame));
        assert_eq!(next_to_build(&mut queued, &mut asked), Some(draw));
        assert_eq!(next_to_build(&mut queued, &mut asked), None);
        assert_eq!(asked.keys.len(), 2, "both compile until collected");
    }

    #[test]
    fn stale_queued_variant_is_dropped() {
        let loading = leaving_out(off::LOCAL_LIGHTS);
        let playing = leaving_out(off::DECALS | off::WEATHER);
        let mut queued = vec![loading, playing];
        let mut asked = Asked {
            frame: 100,
            keys: HashMap::from([(loading, 100 - FORGET_FRAMES), (playing, 99)]),
        };
        assert_eq!(next_to_build(&mut queued, &mut asked), Some(playing));
        assert!(queued.is_empty());
        assert!(!asked.keys.contains_key(&loading));
    }

    #[test]
    fn fallback_variant_supports_required_draw_features() {
        let key = leaving_out(off::DECALS | off::WEATHER | off::SURFACE_MAPS);
        let broad = leaving_out(off::DECALS);
        let close = leaving_out(off::DECALS | off::WEATHER);
        let no_lights = leaving_out(off::DECALS | off::WEATHER | off::LOCAL_LIGHTS);
        let no_screen = VariantKey {
            screen_off: 1,
            ..close
        };
        let scripted = VariantKey {
            scripts: 7,
            ..close
        };
        assert_eq!(
            stand_in(
                [broad, no_lights, close, no_screen, scripted].into_iter(),
                key
            ),
            Some(close)
        );
        assert_eq!(stand_in([no_lights, no_screen].into_iter(), key), None);
    }

    #[test]
    fn unobstructed_scripted_draw_preserves_script() {
        let scripted = |off: u32, scripts: u64| VariantKey {
            scripts,
            ..leaving_out(off)
        };
        let unbaked = off::IRRADIANCE_VOLUMES | off::DECALS | off::CLASSIC_LIGHTING;
        let key = scripted(off::DECALS | off::CLASSIC_LIGHTING, 7);
        let plain = leaving_out(off::DECALS);
        let same = scripted(unbaked, 7);
        let further = scripted(unbaked | off::SUN_SHADOWS, 7);
        let unlit = scripted(unbaked | off::REALISTIC_LIGHTING, 7);
        let another = scripted(unbaked, 8);
        assert_eq!(
            stand_in([plain, further, same, unlit, another].into_iter(), key),
            Some(same)
        );
        assert_eq!(stand_in([plain, unlit, another].into_iter(), key), None);
        let plain_draw = scripted(key.off | off::SCRIPT_MATERIALS, 0);
        assert_eq!(stand_in([same].into_iter(), plain_draw), None);
    }

    #[test]
    fn new_script_preserves_existing_draws() {
        use crate::render::materials::surface_shaders;
        let shader = |value: f32| {
            format!(
                "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {{\n    var out = base;\n    out.roughness = {value:?};\n    return out;\n}}\n"
            )
        };
        surface_shaders::script_index(&shader(0.125)).unwrap();
        let before = surface_shaders::current();
        surface_shaders::script_index(&shader(0.375)).unwrap();
        let after = surface_shaders::current();
        assert_ne!(before, after);
        let with = |scripts| VariantKey {
            scripts,
            ..leaving_out(off::DECALS)
        };
        assert_eq!(
            stand_in([with(before)].into_iter(), with(after)),
            Some(with(before))
        );
        assert_eq!(
            stand_in([with(before), with(after)].into_iter(), with(after)),
            Some(with(after))
        );
    }

    #[test]
    fn bits_match_shader() {
        for (name, bit) in BITS {
            assert_eq!(wgsl_constant(name), *bit, "{name}");
        }
    }

    fn validates(key: VariantKey) {
        let source = key.source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{key:?}: {}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{key:?}: {error:?}"));
    }

    #[test]
    fn individual_feature_bits_produce_valid_shaders() {
        let all = BITS.iter().fold(0, |bits, (_, bit)| bits | bit);
        for family in [
            Family::World,
            #[cfg(feature = "render-water")]
            Family::Water,
        ] {
            validates(VariantKey {
                off: all,
                screen_off: SCREEN_FLAGS,
                family,
                scripts: 0,
            });
            for (_, bit) in BITS {
                validates(VariantKey {
                    off: *bit,
                    screen_off: 0,
                    family,
                    scripts: 0,
                });
            }
        }
    }

    #[test]
    fn frame_omits_only_uniform_disabled_features() {
        let mut frame = FrameFacts::default();
        frame.camera.local_meta[0] = 3.0;
        frame.camera.lighting_params[0] = 1.0;
        frame.camera.ambient[3] = 1.0;
        frame.camera.key_color = [1.0, 1.0, 1.0, 1.0];
        frame.camera.screen_space[0] = crate::render::post::screen_space::FRAME_TRANSMISSION as f32;
        frame.physical_sky = true;
        let scene = SceneFacts {
            lights: LightFacts {
                area: false,
                shadows: true,
                point_shadows: true,
                projected_shadows: false,
                textures: false,
                bounds: None,
            },
            decals: false,
            reflection_probes: true,
            irradiance_volumes: false,
            materials: MaterialFacts::NONE,
            scripts: 0,
        };
        let key = frame_key(&frame, &scene);
        for kept in [
            off::LOCAL_LIGHTS,
            off::LIGHT_SHADOWS,
            off::REFLECTION_PROBES,
            off::SUN_SHADOWS,
            off::REALISTIC_LIGHTING,
            off::PHYSICAL_SKY,
            off::SURFACE_MAPS,
        ] {
            assert_eq!(key.off & kept, 0, "{kept:#x} is used this frame");
        }
        for left_out in [
            off::AREA_LIGHTS,
            off::LIGHT_TEXTURES,
            off::DECALS,
            off::IRRADIANCE_VOLUMES,
            off::CLASSIC_LIGHTING,
            off::CLASSIC_SKY,
            off::SURFACE_LAYERS,
            off::TRANSMISSION,
            off::DEBUG_VIEWS,
            off::WEATHER,
        ] {
            assert_ne!(
                key.off & left_out,
                0,
                "{left_out:#x} is not used this frame"
            );
        }
        let expected_screen_on = {
            use crate::render::post::screen_space::*;
            FRAME_TRANSMISSION | FRAME_POINT_SHADOWS | FRAME_LIGHT_TREE
        };
        assert_eq!(key.screen_off & expected_screen_on, 0);
        assert_eq!(key.screen_off, SCREEN_FLAGS & !expected_screen_on);
        frame.camera.local_meta[0] = 0.0;
        frame.camera.key_color = [0.0; 4];
        frame.camera.weather[0] = 0.5;
        let dark_wet = frame_key(&frame, &scene);
        assert_ne!(dark_wet.off & off::LIGHT_SHADOWS, 0);
        assert_ne!(dark_wet.off & off::SUN_SHADOWS, 0);
        assert_eq!(dark_wet.off & off::WEATHER, 0);
    }

    #[test]
    fn draw_key_combines_frame_and_material_features() {
        let frame = VariantKey {
            off: off::DECALS | off::SURFACE_LAYERS,
            screen_off: 8,
            family: Family::World,
            scripts: 0,
        };
        let draw = frame.for_draw(off::TRANSMISSION | off::SURFACE_MAPS);
        assert_eq!(
            draw.off,
            off::DECALS | off::TRANSMISSION | off::SURFACE_MAPS
        );
        assert_eq!(draw.screen_off, 8);
    }

    #[test]
    fn light_facts_tracks_shadow_kinds_and_reach() {
        use crate::render::lighting::light_tree::GpuLocalLight;
        use crate::render::post::screen_space::{
            FRAME_CLUSTERED_LIGHTS, FRAME_LIGHT_TREE, FRAME_POINT_SHADOWS, FRAME_PROJECTED_SHADOWS,
        };

        let make_light = |pos: [f32; 3], range: f32, shadow_slot: f32| GpuLocalLight {
            data: [
                [pos[0], pos[1], pos[2], 0.0],
                [1.0, 1.0, 1.0, 1.0],
                [0.0, -1.0, 0.0, 0.0],
                [range, shadow_slot, 0.0, 1.0],
            ],
            axis: [0.0; 4],
            extra: [0.0; 4],
        };

        let near_projected = LightFacts::of(&[make_light([10.0, 0.0, 0.0], 20.0, -1.0)]);
        assert!(near_projected.shadows);
        assert!(!near_projected.point_shadows);
        assert!(near_projected.projected_shadows);
        assert!(near_projected.all_within_reach([0.0, 0.0, 0.0], 550.0));

        let mut frame = FrameFacts::default();
        frame.camera.local_meta[0] = 1.0;
        frame.camera.screen_space[0] = FRAME_CLUSTERED_LIGHTS as f32;
        let scene = SceneFacts {
            lights: near_projected,
            ..SceneFacts::default()
        };
        let key = frame_key(&frame, &scene);
        assert_ne!(key.screen_off & FRAME_POINT_SHADOWS, 0);
        assert_eq!(key.screen_off & FRAME_PROJECTED_SHADOWS, 0);
        assert_ne!(key.screen_off & FRAME_LIGHT_TREE, 0);

        let far_point = LightFacts::of(&[make_light([540.0, 0.0, 0.0], 30.0, 1.0)]);
        assert!(far_point.point_shadows);
        assert!(!far_point.projected_shadows);
        assert!(!far_point.all_within_reach([0.0, 0.0, 0.0], 550.0));
        let far_key = frame_key(
            &frame,
            &SceneFacts {
                lights: far_point,
                ..scene
            },
        );
        assert_eq!(far_key.screen_off & FRAME_POINT_SHADOWS, 0);
        assert_ne!(far_key.screen_off & FRAME_PROJECTED_SHADOWS, 0);
        assert_eq!(far_key.screen_off & FRAME_LIGHT_TREE, 0);
    }
}
