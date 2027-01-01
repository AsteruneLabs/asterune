use std::cell::Cell;

use asterune_runtime::instance::AtmosphereComponent;
use asterune_runtime::world;
use bytemuck::{Pod, Zeroable};

#[cfg(feature = "render-atmosphere")]
use crate::render::gfx::pipeline_cache;
use crate::render::layout;
#[cfg(feature = "render-atmosphere")]
use crate::render::layout::Shape;
#[cfg(feature = "render-atmosphere")]
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers};

pub(crate) const KM_PER_METRE: f32 = 0.001;

/// Must match the `ATMOSPHERE_*_SIZE` constants in `atmosphere_physical.wgsl`.
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_TRANSMITTANCE_SIZE: [u32; 2] = [256, 64];
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_MULTISCATTERING_SIZE: [u32; 2] = [32, 32];
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_SKY_VIEW_SIZE: [u32; 2] = [192, 108];
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_AERIAL_SIZE: [u32; 3] = [64, 32, 32];
#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_LUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const ATMOSPHERE_AERIAL_REACH_KM: f32 = 48.0;

const ATMOSPHERE_MARCH_ALTITUDE_KM: f32 = 12.0;

const MOONLIGHT: f32 = 1.0 / 300.0;

pub(crate) const SKY_KEY: f32 = 0.62;

const SKY_LAYER_ALTITUDE_KM: f32 = 5.0;

const TWILIGHT_STOPS: [(f32, f32); 12] = [
    (0.45, 0.0),
    (0.28, 0.25),
    (0.14, 0.7),
    (0.07, 1.15),
    (0.0, 2.1),
    (-0.04, 3.7),
    (-0.06, 4.6),
    (-0.08, 5.4),
    (-0.10, 6.3),
    (-0.14, 7.0),
    (-0.20, 5.0),
    (-0.30, 0.0),
];

pub(crate) fn twilight_gain(sun_height: f32, glow: f32) -> f32 {
    let stops = if sun_height >= TWILIGHT_STOPS[0].0 {
        0.0
    } else if sun_height <= TWILIGHT_STOPS[TWILIGHT_STOPS.len() - 1].0 {
        TWILIGHT_STOPS[TWILIGHT_STOPS.len() - 1].1
    } else {
        TWILIGHT_STOPS
            .windows(2)
            .find(|pair| sun_height <= pair[0].0 && sun_height >= pair[1].0)
            .map_or(0.0, |pair| {
                let t = (pair[0].0 - sun_height) / (pair[0].0 - pair[1].0);
                let t = t * t * (3.0 - 2.0 * t);
                pair[0].1 + (pair[1].1 - pair[0].1) * t
            })
    };
    (stops * glow.clamp(0.0, 4.0)).exp2()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereMedium {
    pub ground_radius: f32,
    pub top_radius: f32,
    pub rayleigh_scattering: glam::Vec3,
    pub rayleigh_scale_height: f32,
    pub mie_scattering: f32,
    pub mie_absorption: f32,
    pub mie_scale_height: f32,
    pub mie_asymmetry: f32,
    pub ozone_absorption: glam::Vec3,
    pub ozone_center: f32,
    pub ozone_half_width: f32,
    pub ground_albedo: f32,
}

impl Default for AtmosphereMedium {
    fn default() -> Self {
        Self::earth()
    }
}

impl AtmosphereMedium {
    pub fn earth() -> Self {
        Self {
            ground_radius: 6360.0,
            top_radius: 6460.0,
            rayleigh_scattering: glam::Vec3::new(5.802e-3, 13.558e-3, 33.100e-3),
            rayleigh_scale_height: 8.0,
            mie_scattering: 3.996e-3,
            mie_absorption: 0.444e-3,
            mie_scale_height: 1.2,
            mie_asymmetry: 0.8,
            ozone_absorption: glam::Vec3::new(0.650e-3, 1.881e-3, 0.085e-3),
            ozone_center: 25.0,
            ozone_half_width: 15.0,
            ground_albedo: 0.3,
        }
    }

    pub fn from_instance(atmosphere: Option<&AtmosphereComponent>) -> Self {
        let mut medium = Self::earth();
        let Some(atmosphere) = atmosphere else {
            return medium;
        };
        let radius = atmosphere.planet_radius.clamp(10.0, 100_000.0);
        let height = medium.top_radius - medium.ground_radius;
        medium.ground_radius = radius;
        medium.top_radius = radius + height;
        medium.rayleigh_scattering *= atmosphere.rayleigh_scattering.clamp(0.0, 20.0);
        let mie = atmosphere.mie_scattering.clamp(0.0, 50.0);
        medium.mie_scattering *= mie;
        medium.mie_absorption *= mie;
        medium.ozone_absorption *= atmosphere.ozone_absorption.clamp(0.0, 20.0);
        medium.mie_asymmetry = (0.8 + atmosphere.glare.clamp(0.0, 10.0) * 0.01).min(0.95);
        medium
    }

    fn extinction(&self, height: f32) -> glam::Vec3 {
        let rayleigh = (-height / self.rayleigh_scale_height.max(1e-3)).exp();
        let mie = (-height / self.mie_scale_height.max(1e-3)).exp();
        let ozone =
            (1.0 - (height - self.ozone_center).abs() / self.ozone_half_width.max(1e-3)).max(0.0);
        self.rayleigh_scattering * rayleigh
            + glam::Vec3::splat((self.mie_scattering + self.mie_absorption) * mie)
            + self.ozone_absorption * ozone
    }

    pub fn transmittance(&self, r: f32, mu: f32, angular_radius: f32) -> glam::Vec3 {
        let r = r.clamp(self.ground_radius, self.top_radius);
        let ratio = self.ground_radius / r;
        let horizon = -(1.0 - ratio * ratio).max(0.0).sqrt();
        let width = angular_radius.max(0.004).sin().max(1e-3);
        let visible = atmosphere_smoothstep(horizon - width, horizon + width, mu);
        if visible <= 0.0 {
            return glam::Vec3::ZERO;
        }
        let mu = mu.max(horizon + width);
        let discriminant = (r * r * (mu * mu - 1.0) + self.top_radius * self.top_radius).max(0.0);
        let reach = (-r * mu + discriminant.sqrt()).max(0.0);
        const SAMPLES: usize = 48;
        let mut depth = glam::Vec3::ZERO;
        let mut previous = 0.0;
        for step in 0..SAMPLES {
            let t = reach * (step as f32 + 0.3) / SAMPLES as f32;
            let radius = (t * t + 2.0 * r * mu * t + r * r).sqrt();
            depth += self.extinction(radius - self.ground_radius) * (t - previous);
            previous = t;
        }
        (-depth).exp() * visible
    }

    pub fn key_attenuation(
        &self,
        altitude_km: f32,
        sun: glam::Vec3,
        angular_radius: f32,
    ) -> glam::Vec3 {
        let r = self.ground_radius + altitude_km.max(0.001);
        let reference = self.zenith_transmittance();
        self.transmittance(r, sun.y, angular_radius) / reference.max(glam::Vec3::splat(1e-4))
    }

    pub fn zenith_transmittance(&self) -> glam::Vec3 {
        self.transmittance(self.ground_radius, 1.0, 0.0)
    }
}

fn atmosphere_smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct AtmosphereUniforms {
    pub planet: [f32; 4],
    pub rayleigh: [f32; 4],
    pub mie_scattering: [f32; 4],
    pub mie_absorption: [f32; 4],
    pub ozone: [f32; 4],
    pub sun_direction: [f32; 4],
    pub sun_illuminance: [f32; 4],
    pub moon_direction: [f32; 4],
    pub moon_illuminance: [f32; 4],
    pub camera: [f32; 4],
    pub settings: [f32; 4],
    pub key: [f32; 4],
    pub ambient: [f32; 4],
    pub celestial: [f32; 4],
    pub cloud_layer: [f32; 4],
    pub cloud_shape: [f32; 4],
    pub cloud_color: [f32; 4],
    pub cloud_wind: [f32; 4],
    pub cloud_shadow: [f32; 4],
    pub cloud_view: [f32; 4],
    pub cloud_pattern: [f32; 4],
    pub cloud_motion: [f32; 4],
    pub fog: [f32; 4],
    pub sky_key: [f32; 4],
    pub fog_ray_to_clip: [[f32; 4]; 4],
    pub fog_layer: [f32; 4],
    pub fog_layer_color: [f32; 4],
    pub fog_layer_emission: [f32; 4],
    pub fog_layer_light: [f32; 4],
    pub fog_layer_origin: [f32; 4],
    pub skybox_top: [f32; 4],
    pub skybox_sides: [[f32; 4]; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct AtmosphereFrame {
    pub medium: AtmosphereMedium,
    pub physical: bool,
    pub sun_angular_radius: f32,
    pub moon_angular_radius: f32,
    pub moon_phase: f32,
    pub latitude_degrees: f32,
    pub sky_brightness: f32,
    pub twilight_glow: f32,
    pub sky_samples: f32,
    #[cfg(feature = "render-atmosphere")]
    pub clouds: CloudSettings,
}

#[cfg(feature = "render-atmosphere")]
#[derive(Clone, Copy, Debug, Default)]
pub struct CloudSettings {
    pub enabled: bool,
    pub cover: f32,
    pub density: f32,
    pub color: glam::Vec3,
    pub wind: glam::Vec2,
    pub altitude: f32,
    pub thickness: f32,
    pub detail: f32,
    pub seed: i32,
    pub scale: f32,
    pub variation: f32,
    pub evolution: f32,
}

impl Default for AtmosphereFrame {
    fn default() -> Self {
        Self {
            medium: AtmosphereMedium::earth(),
            physical: false,
            sun_angular_radius: 0.013,
            moon_angular_radius: (250.0_f32 / 2700.0).atan().sin(),
            moon_phase: 0.5,
            latitude_degrees: 0.0,
            sky_brightness: 1.0,
            twilight_glow: 1.0,
            sky_samples: 16.0,
            #[cfg(feature = "render-atmosphere")]
            clouds: CloudSettings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Celestial {
    pub moon: glam::Vec3,
    pub lit_fraction: f32,
    pub pole: glam::Vec3,
    pub hour_angle: f32,
}

impl Celestial {
    pub(crate) fn new(sun: glam::Vec3, latitude_degrees: f32, moon_phase: f32) -> Self {
        let sun = sun.normalize_or(glam::Vec3::Y);
        let latitude = latitude_degrees.to_radians();
        let pole = glam::Vec3::new(0.0, -latitude.sin(), latitude.cos());
        let noon = glam::Vec3::new(0.0, latitude.cos(), latitude.sin());
        let elongation = moon_phase.rem_euclid(1.0) * std::f32::consts::TAU;
        Self {
            moon: world::moon_direction(sun, latitude_degrees, moon_phase),
            lit_fraction: 0.5 * (1.0 - elongation.cos()),
            pole,
            hour_angle: sun.x.atan2(sun.dot(noon)),
        }
    }
}

impl AtmosphereUniforms {
    pub(crate) fn new(
        frame: &AtmosphereFrame,
        sun: glam::Vec3,
        key: glam::Vec3,
        camera: glam::Vec3,
        seconds: f32,
        physical: bool,
    ) -> Self {
        let medium = &frame.medium;
        let altitude = (camera.y * KM_PER_METRE).max(0.001);
        let reference = medium.zenith_transmittance().max(glam::Vec3::splat(1e-4));
        let sunlight = key * std::f32::consts::PI / reference;
        let celestial = Celestial::new(sun, frame.latitude_degrees, frame.moon_phase);
        let moonlight = sunlight * MOONLIGHT * celestial.lit_fraction;
        let sun = sun.normalize_or(glam::Vec3::Y);
        let twilight = twilight_gain(sun.y, frame.twilight_glow);
        let sunlight = sunlight * twilight;
        let sky_key =
            key * medium.key_attenuation(
                altitude.max(SKY_LAYER_ALTITUDE_KM),
                sun,
                frame.sun_angular_radius,
            ) * twilight;
        Self {
            planet: [
                medium.ground_radius,
                medium.top_radius,
                medium.mie_asymmetry,
                medium.ground_albedo,
            ],
            rayleigh: medium
                .rayleigh_scattering
                .extend(medium.rayleigh_scale_height)
                .to_array(),
            mie_scattering: [
                medium.mie_scattering,
                medium.mie_scattering,
                medium.mie_scattering,
                medium.mie_scale_height,
            ],
            mie_absorption: [
                medium.mie_absorption,
                medium.mie_absorption,
                medium.mie_absorption,
                medium.ozone_center,
            ],
            ozone: medium
                .ozone_absorption
                .extend(medium.ozone_half_width)
                .to_array(),
            sun_direction: sun.extend(frame.sun_angular_radius).to_array(),
            sun_illuminance: sunlight.extend(if physical { 1.0 } else { 0.0 }).to_array(),
            moon_direction: celestial.moon.extend(frame.moon_angular_radius).to_array(),
            moon_illuminance: moonlight.extend(celestial.lit_fraction).to_array(),
            camera: [0.0, medium.ground_radius + altitude, 0.0, KM_PER_METRE],
            settings: [
                ATMOSPHERE_AERIAL_REACH_KM,
                frame.sky_samples.max(4.0),
                if altitude > ATMOSPHERE_MARCH_ALTITUDE_KM {
                    1.0
                } else {
                    0.0
                },
                seconds,
            ],
            key: [0.0; 4],
            ambient: [0.0; 4],
            celestial: celestial.pole.extend(celestial.hour_angle).to_array(),
            cloud_layer: [0.0; 4],
            cloud_shape: [0.0; 4],
            cloud_color: [0.0; 4],
            cloud_wind: [0.0; 4],
            cloud_shadow: [0.0; 4],
            cloud_view: [0.0; 4],
            cloud_pattern: [0.0; 4],
            cloud_motion: [0.0; 4],
            fog: [0.0; 4],
            sky_key: sky_key
                .extend(frame.sky_brightness.clamp(0.0, 4.0))
                .to_array(),
            fog_ray_to_clip: [[0.0; 4]; 4],
            fog_layer: [0.0; 4],
            fog_layer_color: [0.0; 4],
            fog_layer_emission: [0.0; 4],
            fog_layer_light: [0.0; 4],
            fog_layer_origin: [0.0, 0.0, 0.0, 1.0],
            skybox_top: [0.0; 4],
            skybox_sides: [[0.0; 4]; 4],
        }
    }

    #[cfg(feature = "render-atmosphere")]
    fn medium_key(&self) -> [[f32; 4]; 5] {
        [
            self.planet,
            self.rayleigh,
            self.mie_scattering,
            self.mie_absorption,
            self.ozone,
        ]
    }

    #[cfg(feature = "render-atmosphere")]
    fn view_key(&self) -> [[f32; 4]; 11] {
        [
            self.planet,
            self.rayleigh,
            self.mie_scattering,
            self.mie_absorption,
            self.ozone,
            self.sun_direction,
            self.sun_illuminance,
            self.moon_direction,
            self.moon_illuminance,
            self.camera,
            [self.settings[0], 0.0, 0.0, 0.0],
        ]
    }
}

#[cfg(feature = "render-atmosphere")]
struct AtmosphereTable {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

pub fn view(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    bind::view(binding, view)
}

#[cfg(feature = "render-atmosphere")]
fn atmosphere_table(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 3],
    dimension: wgpu::TextureDimension,
) -> AtmosphereTable {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format: ATMOSPHERE_LUT_FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    AtmosphereTable {
        _texture: texture,
        view,
    }
}

pub(crate) struct Atmosphere {
    pub(crate) uniform_buf: wgpu::Buffer,
    current: Cell<AtmosphereUniforms>,
    #[cfg(feature = "render-atmosphere")]
    luts: AtmosphereLuts,
}

#[cfg(feature = "render-atmosphere")]
struct AtmosphereLuts {
    transmittance: AtmosphereTable,
    multiscattering: AtmosphereTable,
    sky_view: AtmosphereTable,
    aerial: AtmosphereTable,
    pub(crate) clamp_sampler: wgpu::Sampler,
    pub(crate) wrap_sampler: wgpu::Sampler,
    transmittance_pipeline: wgpu::ComputePipeline,
    multiscattering_pipeline: wgpu::ComputePipeline,
    sky_view_pipeline: wgpu::ComputePipeline,
    aerial_pipeline: wgpu::ComputePipeline,
    transmittance_bg: wgpu::BindGroup,
    multiscattering_bg: wgpu::BindGroup,
    per_frame_bg: wgpu::BindGroup,
    built_for: Cell<Option<[[f32; 4]; 5]>>,
    view_built_for: Cell<Option<[[f32; 4]; 11]>>,
}

#[cfg(feature = "render-atmosphere")]
const ATMOSPHERE_LUT_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("atmosphere_uniforms"),
        wgsl!("fog_grid"),
        wgsl!("atmosphere_physical"),
        wgsl!("atmosphere_luts"),
    )
});

impl Atmosphere {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let uniform_buf = buffers::uniform(
            device,
            "atmosphere_uniforms",
            std::mem::size_of::<AtmosphereUniforms>() as u64,
        );
        Self {
            #[cfg(feature = "render-atmosphere")]
            luts: AtmosphereLuts::new(device, &uniform_buf),
            uniform_buf,
            current: Cell::new(AtmosphereUniforms::default()),
        }
    }

    pub(crate) fn write(&self, queue: &wgpu::Queue, uniforms: AtmosphereUniforms) {
        self.current.set(uniforms);
        queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
    }

    pub(crate) fn active(&self) -> bool {
        let current = self.current.get();
        current.sun_illuminance[3] > 0.5 || current.cloud_shape[1] > 0.5
    }

    #[cfg(feature = "render-atmosphere")]
    pub(crate) fn clouds_active(&self) -> bool {
        self.current.get().cloud_shape[1] > 0.5
    }

    #[cfg(feature = "render-atmosphere")]
    pub(crate) fn build(&self, encoder: &mut wgpu::CommandEncoder) {
        self.luts.build(encoder, self.current.get());
    }
}

#[cfg(feature = "render-atmosphere")]
impl AtmosphereLuts {
    fn new(device: &wgpu::Device, uniform_buf: &wgpu::Buffer) -> Self {
        let d2 = wgpu::TextureDimension::D2;
        let [tw, th] = ATMOSPHERE_TRANSMITTANCE_SIZE;
        let [mw, mh] = ATMOSPHERE_MULTISCATTERING_SIZE;
        let [sw, sh] = ATMOSPHERE_SKY_VIEW_SIZE;
        let transmittance = atmosphere_table(device, "atmosphere_transmittance", [tw, th, 1], d2);
        let multiscattering =
            atmosphere_table(device, "atmosphere_multiscattering", [mw, mh, 1], d2);
        let sky_view = atmosphere_table(device, "atmosphere_sky_view", [sw, sh, 1], d2);
        let aerial = atmosphere_table(
            device,
            "atmosphere_aerial_perspective",
            ATMOSPHERE_AERIAL_SIZE,
            wgpu::TextureDimension::D3,
        );
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atmosphere_clamp_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let wrap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atmosphere_wrap_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "atmosphere_lut_shader",
            ATMOSPHERE_LUT_SHADER_SOURCE,
        );
        let compute = wgpu::ShaderStages::COMPUTE;

        let sampler = |binding| layout::sampler(binding, compute);
        let transmittance_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atmosphere_transmittance_bgl"),
            entries: &[
                layout::uniform(28, compute),
                layout::storage_texture(40, compute, ATMOSPHERE_LUT_FORMAT),
            ],
        });
        let multiscattering_bgl =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("atmosphere_multiscattering_bgl"),
                entries: &[
                    layout::uniform(28, compute),
                    layout::texture(29, compute),
                    sampler(33),
                    layout::storage_texture(41, compute, ATMOSPHERE_LUT_FORMAT),
                ],
            });
        let per_frame_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atmosphere_per_frame_bgl"),
            entries: &[
                layout::uniform(28, compute),
                layout::texture(29, compute),
                layout::texture(30, compute),
                sampler(33),
                layout::storage_texture(42, compute, ATMOSPHERE_LUT_FORMAT),
                layout::storage_texture(43, compute, ATMOSPHERE_LUT_FORMAT).d3(),
            ],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, entry: &str| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let transmittance_pipeline = pipeline(&transmittance_bgl, "build_transmittance");
        let multiscattering_pipeline = pipeline(&multiscattering_bgl, "build_multiscattering");
        let sky_view_pipeline = pipeline(&per_frame_bgl, "build_sky_view");
        let aerial_pipeline = pipeline(&per_frame_bgl, "build_aerial");
        let uniform = bind::buffer(28, uniform_buf);
        let clamp = bind::sampler(33, &clamp_sampler);
        let transmittance_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere_transmittance_bg"),
            layout: &transmittance_bgl,
            entries: &[uniform.clone(), view(40, &transmittance.view)],
        });
        let multiscattering_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere_multiscattering_bg"),
            layout: &multiscattering_bgl,
            entries: &[
                uniform.clone(),
                view(29, &transmittance.view),
                clamp.clone(),
                view(41, &multiscattering.view),
            ],
        });
        let per_frame_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere_per_frame_bg"),
            layout: &per_frame_bgl,
            entries: &[
                uniform,
                view(29, &transmittance.view),
                view(30, &multiscattering.view),
                clamp,
                view(42, &sky_view.view),
                view(43, &aerial.view),
            ],
        });
        Self {
            transmittance,
            multiscattering,
            sky_view,
            aerial,
            clamp_sampler,
            wrap_sampler,
            transmittance_pipeline,
            multiscattering_pipeline,
            sky_view_pipeline,
            aerial_pipeline,
            transmittance_bg,
            multiscattering_bg,
            per_frame_bg,
            built_for: Cell::new(None),
            view_built_for: Cell::new(None),
        }
    }

    fn build(&self, encoder: &mut wgpu::CommandEncoder, uniforms: AtmosphereUniforms) {
        let key = uniforms.medium_key();
        let view_key = uniforms.view_key();
        let rebuild_medium = self.built_for.get() != Some(key);
        let rebuild_view = rebuild_medium || self.view_built_for.get() != Some(view_key);
        if !rebuild_view {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("atmosphere_tables"),
            timestamp_writes: crate::render::gpu_scopes::compute("atmosphere_tables"),
        });
        if rebuild_medium {
            self.built_for.set(Some(key));
            let [tw, th] = ATMOSPHERE_TRANSMITTANCE_SIZE;
            pass.set_pipeline(&self.transmittance_pipeline);
            pass.set_bind_group(0, &self.transmittance_bg, &[]);
            pass.dispatch_workgroups(tw.div_ceil(8), th.div_ceil(8), 1);
            let [mw, mh] = ATMOSPHERE_MULTISCATTERING_SIZE;
            pass.set_pipeline(&self.multiscattering_pipeline);
            pass.set_bind_group(0, &self.multiscattering_bg, &[]);
            pass.dispatch_workgroups(mw, mh, 1);
        }
        self.view_built_for.set(Some(view_key));
        let [sw, sh] = ATMOSPHERE_SKY_VIEW_SIZE;
        pass.set_pipeline(&self.sky_view_pipeline);
        pass.set_bind_group(0, &self.per_frame_bg, &[]);
        pass.dispatch_workgroups(sw.div_ceil(8), sh.div_ceil(8), 1);
        let [aw, ah, _] = ATMOSPHERE_AERIAL_SIZE;
        pass.set_pipeline(&self.aerial_pipeline);
        pass.dispatch_workgroups(aw.div_ceil(8), ah.div_ceil(8), 1);
    }
}

pub(crate) fn atmosphere_layout_entries(
    visibility: wgpu::ShaderStages,
) -> Vec<wgpu::BindGroupLayoutEntry> {
    #[cfg(feature = "render-atmosphere")]
    {
        let sampler = |binding| layout::sampler(binding, visibility);
        vec![
            layout::uniform(28, visibility),
            layout::texture(29, visibility),
            layout::texture(30, visibility),
            layout::texture(31, visibility),
            layout::texture(32, visibility).d3(),
            sampler(33),
            sampler(34),
        ]
    }
    #[cfg(not(feature = "render-atmosphere"))]
    vec![layout::uniform(28, visibility)]
}

#[derive(Clone)]
pub(crate) struct AtmosphereBindings {
    uniform_buf: wgpu::Buffer,
    #[cfg(feature = "render-atmosphere")]
    tables: AtmosphereTableBindings,
}

#[cfg(feature = "render-atmosphere")]
#[derive(Clone)]
struct AtmosphereTableBindings {
    transmittance: wgpu::TextureView,
    multiscattering: wgpu::TextureView,
    sky_view: wgpu::TextureView,
    aerial: wgpu::TextureView,
    clamp_sampler: wgpu::Sampler,
    wrap_sampler: wgpu::Sampler,
}

impl AtmosphereBindings {
    pub(crate) fn entries(&self) -> Vec<wgpu::BindGroupEntry<'_>> {
        #[cfg(feature = "render-atmosphere")]
        {
            let tables = &self.tables;
            vec![
                bind::buffer(28, &self.uniform_buf),
                bind::view(29, &tables.transmittance),
                bind::view(30, &tables.multiscattering),
                bind::view(31, &tables.sky_view),
                bind::view(32, &tables.aerial),
                bind::sampler(33, &tables.clamp_sampler),
                bind::sampler(34, &tables.wrap_sampler),
            ]
        }
        #[cfg(not(feature = "render-atmosphere"))]
        vec![bind::buffer(28, &self.uniform_buf)]
    }
}

impl Atmosphere {
    pub(crate) fn bindings(&self) -> AtmosphereBindings {
        AtmosphereBindings {
            uniform_buf: self.uniform_buf.clone(),
            #[cfg(feature = "render-atmosphere")]
            tables: AtmosphereTableBindings {
                transmittance: self.luts.transmittance.view.clone(),
                multiscattering: self.luts.multiscattering.view.clone(),
                sky_view: self.luts.sky_view.view.clone(),
                aerial: self.luts.aerial.view.clone(),
                clamp_sampler: self.luts.clamp_sampler.clone(),
                wrap_sampler: self.luts.wrap_sampler.clone(),
            },
        }
    }
}

pub fn sun_direction(clock_time: f32, latitude_degrees: f32) -> glam::Vec3 {
    world::sun_direction(clock_time, latitude_degrees)
}

pub(crate) struct CloudPattern {
    pub offset: glam::Vec2,
    pub turn: f32,
    #[cfg(feature = "render-atmosphere")]
    pub slice: f32,
}

impl CloudPattern {
    pub(crate) fn of(seed: i32) -> Self {
        let mut state = u64::from((seed as u32).wrapping_add(3)) ^ 0x51_7cc1_b727_220a;
        let mut next = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
        };
        Self {
            offset: glam::Vec2::new(next(), next()),
            turn: next() * std::f32::consts::TAU,
            #[cfg(feature = "render-atmosphere")]
            slice: next(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overhead_sun_unattenuated() {
        let medium = AtmosphereMedium::earth();
        let attenuation = medium.key_attenuation(0.001, glam::Vec3::Y, 0.00465);
        for channel in attenuation.to_array() {
            assert!((channel - 1.0).abs() < 1e-3, "{attenuation:?}");
        }
    }

    #[test]
    fn setting_sun_reddens_and_dims() {
        let medium = AtmosphereMedium::earth();
        let at = |degrees: f32| {
            let radians = degrees.to_radians();
            medium.key_attenuation(
                0.001,
                glam::Vec3::new(radians.cos(), radians.sin(), 0.0),
                0.00465,
            )
        };
        let noon = at(60.0);
        let evening = at(8.0);
        let sunset = at(1.0);
        let night = at(-6.0);
        assert!(evening.x < noon.x && evening.z < noon.z);
        assert!(sunset.x / sunset.z > 3.0, "{sunset:?}");
        assert!(sunset.x < evening.x);
        assert_eq!(night, glam::Vec3::ZERO);
    }

    #[test]
    fn twilight_gain_profile() {
        assert_eq!(twilight_gain(1.0, 1.0), 1.0);
        assert_eq!(twilight_gain(0.5, 1.0), 1.0);
        assert_eq!(twilight_gain(-0.5, 1.0), 1.0);
        assert!(twilight_gain(0.0, 1.0) > 4.0);
        assert!(twilight_gain(-0.1, 1.0) > twilight_gain(0.0, 1.0));
        for height in [0.1, 0.0, -0.05, -0.12, -0.2] {
            assert_eq!(twilight_gain(height, 0.0), 1.0);
            let one = twilight_gain(height, 1.0).log2();
            assert!((twilight_gain(height, 2.0).log2() - 2.0 * one).abs() < 1e-4);
        }
        let mut previous = twilight_gain(0.3, 1.0);
        for step in 1..=80 {
            let gain = twilight_gain(0.3 - step as f32 * 0.01, 1.0);
            assert!(
                (gain.log2() - previous.log2()).abs() < 1.5,
                "at step {step}"
            );
            previous = gain;
        }
    }

    #[test]
    fn moon_phase_position() {
        let latitude = 30.0_f32;
        let on_path = {
            let h = 1.1_f32;
            let phi = latitude.to_radians();
            glam::Vec3::new(h.sin(), h.cos() * phi.cos(), h.cos() * phi.sin())
        };
        let full = Celestial::new(on_path, latitude, 0.5);
        assert!(full.moon.distance(-on_path) < 1e-4, "{:?}", full.moon);
        assert!((full.lit_fraction - 1.0).abs() < 1e-6);
        let new = Celestial::new(on_path, latitude, 0.0);
        assert!(new.moon.distance(on_path) < 1e-4);
        assert!(new.lit_fraction < 1e-6);
        assert!((Celestial::new(on_path, latitude, 0.25).lit_fraction - 0.5).abs() < 1e-4);
        assert!((full.hour_angle - 1.1).abs() < 1e-4, "{}", full.hour_angle);
    }

    #[test]
    fn sky_uniform_matches_shader() {
        let source = wgsl!("atmosphere_uniforms");
        let body = source
            .split_once("struct AtmosphereUniforms {")
            .expect("declared")
            .1
            .split_once("\n}")
            .expect("closed")
            .0;
        let bytes: usize = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//") && line.ends_with(','))
            .map(|line| if line.contains("mat4x4") { 64 } else { 16 })
            .sum();
        assert_eq!(bytes, std::mem::size_of::<AtmosphereUniforms>());
    }

    #[cfg(feature = "render-atmosphere")]
    #[test]
    fn table_sizes_match_shader() {
        let source = wgsl!("atmosphere_physical");
        let [tw, th] = ATMOSPHERE_TRANSMITTANCE_SIZE;
        let [mw, mh] = ATMOSPHERE_MULTISCATTERING_SIZE;
        let [sw, sh] = ATMOSPHERE_SKY_VIEW_SIZE;
        let [aw, ah, ad] = ATMOSPHERE_AERIAL_SIZE;
        for declared in [
            format!("ATMOSPHERE_TRANSMITTANCE_SIZE: vec2<f32> = vec2<f32>({tw}.0, {th}.0)"),
            format!("ATMOSPHERE_MULTISCATTERING_SIZE: vec2<f32> = vec2<f32>({mw}.0, {mh}.0)"),
            format!("ATMOSPHERE_SKY_VIEW_SIZE: vec2<f32> = vec2<f32>({sw}.0, {sh}.0)"),
            format!("ATMOSPHERE_AERIAL_SIZE: vec3<f32> = vec3<f32>({aw}.0, {ah}.0, {ad}.0)"),
        ] {
            assert!(
                source.contains(&declared),
                "the shader does not declare {declared}"
            );
        }
    }
}
