use std::cell::{Cell, RefCell};

use asterune_runtime::instance::Region;
use asterune_runtime::instance::object::{ComponentKind, FogVolume};
use asterune_runtime::world::World;
use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::particles::PARTICLE_EMISSION_GRID;
use crate::render::shaders::Wgsl;
use crate::render::sky::atmosphere::view;
use crate::render::sky::fog_layer::{DEFAULT_SMOOTHING, FogSettings, noise_offset};
use crate::render::{bind, buffers};

const FOG_SIZE: [u32; 3] = [192, 108, 36];

pub(crate) fn fog_grid(divisor: u32) -> [u32; 3] {
    let divisor = divisor.max(1);
    FOG_SIZE.map(|n| (n / divisor).max(8))
}
const FOG_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const INJECTED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(crate) const MAX_FOG_VOLUMES: usize = 32;
const WATER_ALBEDO: f32 = 0.3;
const WATER_ANISOTROPY: f32 = 0.6;

const VOLUMETRIC_FOG_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        crate::render::shaders::ATMOSPHERE,
        wgsl!("screen_trace"),
        crate::render::shaders::LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("fog_uniforms"),
        wgsl!("volumetric_fog"),
    )
});

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FogUniforms {
    ray_to_clip: [[f32; 4]; 4],
    clip_to_ray: [[f32; 4]; 4],
    previous_ray_to_clip: [[f32; 4]; 4],
    history: [f32; 4],
    params: [f32; 4],
    haze: [f32; 4],
    lamps: [[u32; 4]; 4],
    layer_noise: [f32; 4],
    layer_noise_offset: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuFogVolume {
    world_to_local: [[f32; 4]; 4],
    albedo_density: [f32; 4],
    emission: [f32; 4],
    shape: [f32; 4],
    noise: [f32; 4],
    noise_offset: [f32; 4],
    texture: [u32; 4],
}

pub(crate) const DENSITY_TEXTURE_SLOTS: usize = 4;

const DENSITY_TEXTURE_BINDING: u32 = 8;

impl GpuFogVolume {
    pub fn new(
        fog: &FogVolume,
        position: glam::Vec3,
        rotation: glam::Quat,
        size: glam::Vec3,
    ) -> Self {
        let half = (size * 0.5).max(glam::Vec3::splat(0.05));
        let local_to_world =
            glam::Mat4::from_scale_rotation_translation(half, rotation.normalize(), position);
        let emission = glam::Vec3::from_array(fog.emission) * fog.emission_brightness.max(0.0);
        Self {
            world_to_local: local_to_world.inverse().to_cols_array_2d(),
            albedo_density: glam::Vec3::from_array(fog.albedo)
                .clamp(glam::Vec3::ZERO, glam::Vec3::ONE)
                .extend(fog.density.max(0.0))
                .to_array(),
            emission: emission.extend(fog.anisotropy.clamp(-0.9, 0.9)).to_array(),
            shape: [
                f32::from(fog.shape.min(2)),
                fog.edge_fade.clamp(0.0, 1.0),
                if fog.height_falloff > 0.01 {
                    1.0 / fog.height_falloff
                } else {
                    0.0
                },
                half.y,
            ],
            noise: [0.0; 4],
            noise_offset: [0.0; 4],
            texture: [0; 4],
        }
    }

    pub fn with_noise(mut self, fog: &FogVolume, seconds: f64) -> Self {
        let strength = fog.noise.clamp(0.0, 1.0);
        if strength > 0.0 {
            let frequency = 1.0 / fog.noise_scale.max(0.01);
            let drift = glam::Vec3::from_array(fog.noise_velocity) * frequency;
            self.noise = [strength, frequency, 0.0, 0.0];
            self.noise_offset = noise_offset(drift, seconds).extend(0.0).to_array();
        }
        self
    }

    pub fn with_density_texture(mut self, key: u32) -> Self {
        self.texture = [0, key, 1, 0];
        self
    }

    pub fn water(
        position: glam::Vec3,
        rotation: glam::Quat,
        size: glam::Vec3,
        color: glam::Vec3,
        transparency: f32,
    ) -> Self {
        let half = (size * 0.5).max(glam::Vec3::splat(0.05));
        let local_to_world =
            glam::Mat4::from_scale_rotation_translation(half, rotation.normalize(), position);
        let reach = 10.0 + 190.0 * transparency.clamp(0.02, 0.98);
        let hue = color.max(glam::Vec3::splat(1e-4));
        Self {
            world_to_local: local_to_world.inverse().to_cols_array_2d(),
            albedo_density: (hue / hue.max_element() * WATER_ALBEDO)
                .extend(3.9 / reach)
                .to_array(),
            emission: [0.0, 0.0, 0.0, WATER_ANISOTROPY],
            shape: [0.0, 0.0, 0.0, half.y],
            noise: [0.0; 4],
            noise_offset: [0.0; 4],
            texture: [0; 4],
        }
    }

    fn depth_range(&self, eye: glam::Vec3) -> (f32, f32) {
        let transform = glam::Mat4::from_cols_array_2d(&self.world_to_local).inverse();
        let distance = transform.w_axis.truncate().distance(eye);
        let radius = transform.transform_vector3(glam::Vec3::ONE).length();
        (distance - radius, distance + radius)
    }

    fn center(&self) -> glam::Vec3 {
        glam::Mat4::from_cols_array_2d(&self.world_to_local)
            .inverse()
            .transform_point3(glam::Vec3::ZERO)
    }
}

struct FogAmbient {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    size: [u32; 3],
}

impl FogAmbient {
    fn new(
        device: &wgpu::Device,
        pipeline: &wgpu::ComputePipeline,
        [uniform, volumes]: [&wgpu::Buffer; 2],
        [x, y, z]: [u32; 3],
    ) -> Self {
        let size = [x.div_ceil(3), y.div_ceil(3), z];
        let view = fog_texture(device, "fog_ambient", size, FOG_FORMAT);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fog_ambient_bg"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[
                bind::buffer(0, uniform),
                bind::buffer(1, volumes),
                bind::view(3, &view),
            ],
        });
        Self { view, group, size }
    }
}

fn fog_texture(
    device: &wgpu::Device,
    label: &str,
    [width, height, depth_or_array_layers]: [u32; 3],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

pub(crate) struct VolumetricFog {
    uniform_buf: wgpu::Buffer,
    volume_buf: wgpu::Buffer,
    particle_bake_pipeline: wgpu::ComputePipeline,
    particle_bake_bg: wgpu::BindGroup,
    particle_tex_view: wgpu::TextureView,
    ambient_pipeline: wgpu::ComputePipeline,
    ambient: FogAmbient,
    needs_ambient: Cell<bool>,
    inject_pipeline: wgpu::ComputePipeline,
    integrate_pipeline: wgpu::ComputePipeline,
    inject_bgl: wgpu::BindGroupLayout,
    integrate_bgl: wgpu::BindGroupLayout,
    inject_bgs: RefCell<[wgpu::BindGroup; 2]>,
    integrate_bgs: [wgpu::BindGroup; 2],
    injected: [wgpu::TextureView; 2],
    density: DensityTextures,
    pub(crate) integrated_view: wgpu::TextureView,
    size: [u32; 3],
    parity: Cell<usize>,
    frame: Cell<u32>,
    previous: Cell<Option<(glam::Mat4, glam::Vec3, f32)>>,
    volumes: RefCell<Vec<GpuFogVolume>>,
    lamps: Cell<bool>,
    lamp_list: Cell<Option<([u32; 16], usize)>>,
    active: Cell<bool>,
    pub(crate) particle_emission: wgpu::Buffer,
    particle_glow: Cell<bool>,
    rays: Cell<Option<([[f32; 4]; 4], f32)>>,
}

struct DensityTextures {
    textures: std::collections::HashMap<u32, (wgpu::TextureView, f32)>,
    bound: Cell<[u32; DENSITY_TEXTURE_SLOTS]>,
    placeholder: wgpu::TextureView,
}

impl DensityTextures {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            textures: std::collections::HashMap::new(),
            bound: Cell::new([0; DENSITY_TEXTURE_SLOTS]),
            placeholder: density_texture(device, queue, [1, 1, 1], &[255]),
        }
    }

    fn views(
        &self,
        bound: [u32; DENSITY_TEXTURE_SLOTS],
    ) -> [&wgpu::TextureView; DENSITY_TEXTURE_SLOTS] {
        bound.map(|key| {
            self.textures
                .get(&key)
                .map_or(&self.placeholder, |(view, _)| view)
        })
    }

    fn assign(
        &self,
        volumes: &mut [GpuFogVolume],
        camera: glam::Vec3,
    ) -> Option<[u32; DENSITY_TEXTURE_SLOTS]> {
        let mut wanted: Vec<(u32, f32)> = Vec::new();
        for volume in volumes.iter() {
            let key = volume.texture[1];
            if volume.texture[2] == 0 || !self.textures.contains_key(&key) {
                continue;
            }
            let distance = volume.center().distance_squared(camera);
            match wanted.iter_mut().find(|(held, _)| *held == key) {
                Some((_, nearest)) => *nearest = nearest.min(distance),
                None => wanted.push((key, distance)),
            }
        }
        wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
        wanted.truncate(DENSITY_TEXTURE_SLOTS);
        let was = self.bound.get();
        let wanted_key = |key: u32| wanted.iter().any(|(held, _)| *held == key);
        let mut bound = was.map(|key| if wanted_key(key) { key } else { 0 });
        for (key, _) in &wanted {
            if !bound.contains(key)
                && let Some(free) = bound.iter_mut().find(|slot| **slot == 0)
            {
                *free = *key;
            }
        }
        for volume in volumes.iter_mut().filter(|volume| volume.texture[2] != 0) {
            let key = volume.texture[1];
            let slot = bound.iter().position(|held| *held == key);
            volume.texture[0] = slot.map_or(0, |slot| slot as u32 + 1);
            let mean = self.textures.get(&key).map_or(0.0, |(_, mean)| *mean);
            volume.texture[3] = mean.to_bits();
        }
        self.bound.set(bound);
        (bound != was).then_some(bound)
    }
}

fn density_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: [u32; 3],
    density: &[u8],
) -> wgpu::TextureView {
    let extent = wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: size[2],
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fog_density_texture"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        density,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0]),
            rows_per_image: Some(size[1]),
        },
        extent,
    );
    texture.create_view(&Default::default())
}

impl VolumetricFog {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera_bgl: &wgpu::BindGroupLayout,
        size: [u32; 3],
    ) -> Self {
        let uniform_buf = buffers::uniform(
            device,
            "fog_uniforms",
            std::mem::size_of::<FogUniforms>() as u64,
        );
        let volume_buf = buffers::storage(
            device,
            "fog_volumes",
            (MAX_FOG_VOLUMES * std::mem::size_of::<GpuFogVolume>()) as u64,
        );
        let [gx, gy, gz] = PARTICLE_EMISSION_GRID;
        let particle_emission = buffers::storage(
            device,
            "fog_particle_emission",
            u64::from(gx * gy * gz * 3 * 4),
        );
        let compute = wgpu::ShaderStages::COMPUTE;

        let storage = |binding, format| layout::storage_texture(binding, compute, format).d3();
        let particle_tex_view = fog_texture(
            device,
            "fog_particle_glow_tex",
            PARTICLE_EMISSION_GRID,
            FOG_FORMAT,
        );
        let ambient_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_ambient_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                storage(3, FOG_FORMAT),
            ],
        });
        let particle_bake_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_particle_bake_bgl"),
            entries: &[layout::storage(5, compute), storage(7, FOG_FORMAT)],
        });
        let particle_bake_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fog_particle_bake_bg"),
            layout: &particle_bake_bgl,
            entries: &[
                bind::buffer(5, &particle_emission),
                view(7, &particle_tex_view),
            ],
        });
        let mut inject_entries = vec![
            layout::uniform(0, compute),
            layout::storage(1, compute),
            layout::texture(2, compute).d3(),
            layout::texture(12, compute).d3(),
            storage(4, INJECTED_FORMAT),
            layout::texture(6, compute).d3(),
        ];
        inject_entries.extend(
            (0..DENSITY_TEXTURE_SLOTS as u32)
                .map(|slot| layout::texture(DENSITY_TEXTURE_BINDING + slot, compute).d3()),
        );
        let inject_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_inject_bgl"),
            entries: &inject_entries,
        });
        let integrate_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_integrate_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::texture(1, compute).unfilterable().d3(),
                storage(2, FOG_FORMAT),
            ],
        });
        let inject_shader = crate::render::builtin_shaders::module(
            device,
            "fog_inject_shader",
            VOLUMETRIC_FOG_SHADER_SOURCE,
        );
        let integrate_shader = crate::render::builtin_shaders::module(
            device,
            "fog_integrate_shader",
            wgsl_join!(
                wgsl!("fog_grid"),
                wgsl!("fog_uniforms"),
                wgsl!("volumetric_fog_integrate")
            ),
        );
        let pipeline = |label, layouts: &[Option<&wgpu::BindGroupLayout>], module, entry| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let particle_bake_pipeline = pipeline(
            "fog_particle_bake",
            &[Some(camera_bgl), Some(&particle_bake_bgl)],
            &inject_shader,
            "bake_particle_glow",
        );
        let ambient_pipeline = pipeline(
            "fog_ambient",
            &[Some(camera_bgl), Some(&ambient_bgl)],
            &inject_shader,
            "bake_fog_ambient",
        );
        let ambient = FogAmbient::new(device, &ambient_pipeline, [&uniform_buf, &volume_buf], size);
        let inject_pipeline = pipeline(
            "fog_inject",
            &[Some(camera_bgl), Some(&inject_bgl)],
            &inject_shader,
            "inject",
        );
        let integrate_pipeline = pipeline(
            "fog_integrate",
            &[Some(&integrate_bgl)],
            &integrate_shader,
            "integrate",
        );
        let density = DensityTextures::new(device, queue);
        let (integrated_view, injected, integrate_bgs) =
            Self::grid(device, size, &integrate_bgl, &uniform_buf);
        let inject_bgs = Self::inject_groups(
            device,
            &inject_bgl,
            &uniform_buf,
            &volume_buf,
            &injected,
            [&particle_tex_view, &ambient.view],
            density.views(density.bound.get()),
        );
        Self {
            uniform_buf,
            volume_buf,
            particle_bake_pipeline,
            particle_bake_bg,
            particle_tex_view,
            ambient_pipeline,
            ambient,
            needs_ambient: Cell::new(false),
            inject_pipeline,
            integrate_pipeline,
            inject_bgl,
            integrate_bgl,
            inject_bgs: RefCell::new(inject_bgs),
            integrate_bgs,
            injected,
            density,
            integrated_view,
            size,
            parity: Cell::new(0),
            frame: Cell::new(0),
            previous: Cell::new(None),
            volumes: RefCell::new(Vec::new()),
            lamps: Cell::new(false),
            lamp_list: Cell::new(None),
            active: Cell::new(false),
            particle_emission,
            particle_glow: Cell::new(false),
            rays: Cell::new(None),
        }
    }

    fn grid(
        device: &wgpu::Device,
        size: [u32; 3],
        integrate_bgl: &wgpu::BindGroupLayout,
        uniform_buf: &wgpu::Buffer,
    ) -> (
        wgpu::TextureView,
        [wgpu::TextureView; 2],
        [wgpu::BindGroup; 2],
    ) {
        let injected = ["fog_injected_a", "fog_injected_b"]
            .map(|label| fog_texture(device, label, size, INJECTED_FORMAT));
        let integrated_view = fog_texture(device, "fog_integrated", size, FOG_FORMAT);
        let integrate_bgs = std::array::from_fn(|read| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fog_integrate_bg"),
                layout: integrate_bgl,
                entries: &[
                    bind::buffer(0, uniform_buf),
                    view(1, &injected[read]),
                    view(2, &integrated_view),
                ],
            })
        });
        (integrated_view, injected, integrate_bgs)
    }

    fn inject_groups(
        device: &wgpu::Device,
        inject_bgl: &wgpu::BindGroupLayout,
        uniform_buf: &wgpu::Buffer,
        volume_buf: &wgpu::Buffer,
        injected: &[wgpu::TextureView; 2],
        [particle_tex_view, ambient]: [&wgpu::TextureView; 2],
        density: [&wgpu::TextureView; DENSITY_TEXTURE_SLOTS],
    ) -> [wgpu::BindGroup; 2] {
        std::array::from_fn(|write| {
            let mut entries = vec![
                bind::buffer(0, uniform_buf),
                bind::buffer(1, volume_buf),
                view(2, &injected[1 - write]),
                view(4, &injected[write]),
                view(6, particle_tex_view),
                view(12, ambient),
            ];
            entries.extend(
                density
                    .iter()
                    .enumerate()
                    .map(|(slot, texture)| view(DENSITY_TEXTURE_BINDING + slot as u32, texture)),
            );
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fog_inject_bg"),
                layout: inject_bgl,
                entries: &entries,
            })
        })
    }

    fn rebind(&self, device: &wgpu::Device, bound: [u32; DENSITY_TEXTURE_SLOTS]) {
        *self.inject_bgs.borrow_mut() = Self::inject_groups(
            device,
            &self.inject_bgl,
            &self.uniform_buf,
            &self.volume_buf,
            &self.injected,
            [&self.particle_tex_view, &self.ambient.view],
            self.density.views(bound),
        );
    }

    pub(crate) fn set_density_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: u32,
        volume: &asterune_texture::volume::DensityVolume,
    ) {
        let voxels = volume
            .size
            .iter()
            .map(|&edge| edge as usize)
            .product::<usize>();
        if key == 0 || voxels == 0 || volume.density.len() != voxels {
            return;
        }
        let mean = volume
            .density
            .iter()
            .map(|&value| u64::from(value))
            .sum::<u64>() as f32
            / (voxels as f32 * 255.0);
        let view = density_texture(device, queue, volume.size, &volume.density);
        self.density.textures.insert(key, (view, mean));
        let bound = self.density.bound.get();
        if bound.contains(&key) {
            self.rebind(device, bound);
        }
    }

    pub(crate) fn has_density_texture(&self, key: u32) -> bool {
        self.density.textures.contains_key(&key)
    }

    pub(crate) fn forget_density_textures(&mut self, device: &wgpu::Device, keys: &[u32]) {
        for key in keys {
            self.density.textures.remove(key);
        }
        let bound = self.density.bound.get();
        if bound.iter().any(|key| keys.contains(key)) {
            let kept = bound.map(|key| if keys.contains(&key) { 0 } else { key });
            self.density.bound.set(kept);
            self.rebind(device, kept);
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: [u32; 3]) -> bool {
        if self.size == size {
            return false;
        }
        let (integrated_view, injected, integrate_bgs) =
            Self::grid(device, size, &self.integrate_bgl, &self.uniform_buf);
        self.ambient = FogAmbient::new(
            device,
            &self.ambient_pipeline,
            [&self.uniform_buf, &self.volume_buf],
            size,
        );
        self.integrated_view = integrated_view;
        self.injected = injected;
        self.integrate_bgs = integrate_bgs;
        self.rebind(device, self.density.bound.get());
        self.size = size;
        self.previous.set(None);
        true
    }

    #[cfg(feature = "particles")]
    pub(crate) fn set_particle_glow(&self, glow: bool) {
        self.particle_glow.set(glow);
    }

    #[cfg(feature = "particles")]
    pub(crate) fn rays(&self) -> Option<([[f32; 4]; 4], f32)> {
        self.rays.get()
    }

    pub(crate) fn set_volumes(&self, volumes: Vec<GpuFogVolume>) {
        *self.volumes.borrow_mut() = volumes;
    }

    pub(crate) fn set_lamps(&self, lamps: bool) {
        self.lamps.set(lamps);
    }

    pub(crate) fn set_lamp_list(&self, volumetric: impl Iterator<Item = usize>) {
        let mut list = [0u32; 16];
        let mut count = 0;
        for index in volumetric {
            if count == list.len() {
                self.lamp_list.set(None);
                return;
            }
            list[count] = index as u32;
            count += 1;
        }
        self.lamp_list.set(Some((list, count)));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enabled: bool,
        reach: f32,
        haze: bool,
        layer: Option<&FogSettings>,
        place: Option<&FogSettings>,
        ndc_to_ray: glam::Mat4,
        camera: glam::Vec3,
    ) -> ([f32; 4], [[f32; 4]; 4]) {
        let mut volumes = self.volumes.borrow_mut();
        let lamps = self.lamps.get();
        let glow = self.particle_glow.get();
        let active = enabled && (haze || lamps || glow || layer.is_some() || !volumes.is_empty());
        self.active.set(active);
        self.rays.set(None);
        if !enabled {
            self.particle_glow.set(false);
        }
        if !active {
            self.previous.set(None);
            return ([0.0; 4], [[0.0; 4]; 4]);
        }
        if volumes.len() > MAX_FOG_VOLUMES {
            volumes.sort_by(|a, b| {
                a.center()
                    .distance_squared(camera)
                    .total_cmp(&b.center().distance_squared(camera))
            });
            volumes.truncate(MAX_FOG_VOLUMES);
        }
        if let Some(bound) = self.density.assign(&mut volumes, camera) {
            self.rebind(device, bound);
        }
        if !volumes.is_empty() {
            queue.write_buffer(&self.volume_buf, 0, bytemuck::cast_slice(&volumes));
        }
        let ray_to_clip = ndc_to_ray.inverse();
        let frame = self.frame.get().wrapping_add(1);
        self.frame.set(frame);
        let (previous_ray_to_clip, history) = match self.previous.get() {
            Some((matrix, previous_camera, previous_reach)) => {
                let moved = previous_camera - camera;
                let keep = if previous_reach != reach || moved.length() > reach * 0.25 {
                    0.0
                } else {
                    place.map_or(DEFAULT_SMOOTHING, |fog| fog.smoothing)
                };
                (matrix, moved.extend(keep))
            }
            None => (ray_to_clip, glam::Vec4::ZERO),
        };
        self.previous.set(Some((ray_to_clip, camera, reach)));
        let stationary =
            history.truncate() == glam::Vec3::ZERO && previous_ray_to_clip == ray_to_clip;
        let ray_to_clip = ray_to_clip.to_cols_array_2d();
        let mut bounds = (reach, 0.0_f32);
        for volume in volumes.iter() {
            let (near, far) = volume.depth_range(camera);
            bounds = (bounds.0.min(near), bounds.1.max(far));
        }
        let bake_ambient = layer.is_some_and(|fog| fog.ambient > 0.0) || bounds.0 <= 0.0;
        self.needs_ambient.set(bake_ambient);
        let uniforms = FogUniforms {
            ray_to_clip,
            clip_to_ray: ndc_to_ray.to_cols_array_2d(),
            previous_ray_to_clip: previous_ray_to_clip.to_cols_array_2d(),
            history: history.to_array(),
            params: [
                reach,
                if haze { 1.0 } else { 0.0 },
                frame as f32,
                volumes.len() as f32,
            ],
            haze: [
                if stationary { 1.0 } else { 0.0 },
                if lamps { 1.0 } else { 0.0 },
                if glow { 1.0 } else { 0.0 },
                self.lamp_list.get().map_or(-1.0, |(_, count)| count as f32),
            ],
            lamps: {
                let list = self.lamp_list.get().map_or([0; 16], |(list, _)| list);
                std::array::from_fn(|row| std::array::from_fn(|column| list[row * 4 + column]))
            },
            layer_noise: [
                layer.map_or(0.0, |fog| fog.noise),
                layer.map_or(0.0, |fog| fog.noise_frequency),
                bounds.0,
                bounds.1,
            ],
            layer_noise_offset: layer
                .map_or(glam::Vec3::ZERO, |fog| fog.noise_offset)
                .extend(if bake_ambient { 1.0 } else { 0.0 })
                .to_array(),
        };
        queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
        self.rays.set(Some((ray_to_clip, reach)));
        (
            [reach, 1.0, if haze { 1.0 } else { 0.0 }, camera.y],
            ray_to_clip,
        )
    }

    pub(crate) fn active(&self) -> bool {
        self.active.get()
    }

    pub(crate) fn suspend(&self) -> ([f32; 4], [[f32; 4]; 4]) {
        self.active.set(false);
        self.rays.set(None);
        ([0.0; 4], [[0.0; 4]; 4])
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder, camera_bg: &wgpu::BindGroup) {
        if !self.active.get() {
            return;
        }
        let write = self.parity.get();
        self.parity.set(1 - write);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("volumetric_fog"),
            timestamp_writes: crate::render::gpu_scopes::compute("volumetric_fog"),
        });
        if self.particle_glow.get() {
            let [gx, gy, gz] = PARTICLE_EMISSION_GRID;
            pass.set_pipeline(&self.particle_bake_pipeline);
            pass.set_bind_group(0, camera_bg, &[]);
            pass.set_bind_group(1, &self.particle_bake_bg, &[]);
            pass.dispatch_workgroups(gx.div_ceil(4), gy.div_ceil(4), gz.div_ceil(4));
        }
        if self.needs_ambient.get() {
            let [x, y, z] = self.ambient.size;
            pass.set_pipeline(&self.ambient_pipeline);
            pass.set_bind_group(0, camera_bg, &[]);
            pass.set_bind_group(1, &self.ambient.group, &[]);
            pass.dispatch_workgroups(x.div_ceil(8), y.div_ceil(8), z);
        }
        pass.set_pipeline(&self.inject_pipeline);
        pass.set_bind_group(0, camera_bg, &[]);
        pass.set_bind_group(1, &self.inject_bgs.borrow()[write], &[]);
        let [x, y, z] = self.size;
        pass.dispatch_workgroups(x.div_ceil(8), y.div_ceil(8), z);
        drop(pass);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("volumetric_fog_integrate"),
            timestamp_writes: crate::render::gpu_scopes::compute("volumetric_fog_integrate"),
        });
        pass.set_pipeline(&self.integrate_pipeline);
        pass.set_bind_group(0, &self.integrate_bgs[write], &[]);
        pass.dispatch_workgroups(x.div_ceil(8), y.div_ceil(8), 1);
    }
}

pub fn density_texture_key(source: &str) -> u32 {
    let hash = source.trim().bytes().fold(0x811c_9dc5u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    hash.max(1)
}

fn drawn(world: &World) -> impl Iterator<Item = (&FogVolume, Region)> {
    world
        .instances()
        .regions(ComponentKind::FogVolume)
        .filter_map(|(_, object, region)| {
            let fog = object.fog_volume()?;
            (fog.enabled && fog.density > 0.0).then_some((fog, region))
        })
}

pub fn fog_density_sources(world: &World) -> Vec<String> {
    let mut sources: Vec<String> = drawn(world)
        .map(|(fog, _)| fog.density_texture.trim())
        .filter(|source| !source.is_empty())
        .map(str::to_owned)
        .collect();
    sources.sort_unstable();
    sources.dedup();
    sources
}

pub fn fog_volumes(world: &World) -> Vec<GpuFogVolume> {
    drawn(world)
        .map(|(fog, region)| {
            let volume = GpuFogVolume::new(fog, region.position, region.rotation, region.size)
                .with_noise(fog, world.clock());
            match fog.density_texture.trim() {
                "" => volume,
                source => volume.with_density_texture(density_texture_key(source)),
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::render::{Gfx, bind};

    const DENSITY_TEXTURE_STUB: &str =
        "fn fog_density_texture(slot: u32, uvw: vec3<f32>) -> f32 { return 1.0; }";

    pub(crate) fn function(shader: &str, name: &str) -> String {
        let start = shader.find(&format!("fn {name}(")).expect("declared");
        let end = shader[start..].find("\n}\n").expect("closed") + start + 3;
        shader[start..end].to_owned()
    }

    pub(crate) fn evaluate(gfx: &Gfx, functions: &str, body: &str, count: usize) -> Vec<f32> {
        evaluate_bound(gfx, "", &[], functions, body, count)
    }

    fn evaluate_bound(
        gfx: &Gfx,
        declarations: &str,
        entries: &[wgpu::BindGroupEntry],
        functions: &str,
        body: &str,
        count: usize,
    ) -> Vec<f32> {
        let source = format!(
            "struct Out {{ values: array<f32> }}\n\
             @group(0) @binding(0) var<storage, read_write> out: Out;\n\
             {declarations}\n\
             {functions}\n\
             @compute @workgroup_size(1) fn main() {{\n{body}\n}}\n"
        );
        let device = &gfx.device;
        let module = crate::render::builtin_shaders::module(device, "fog_density_test", source);
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let size = (count * 4) as u64;
        let storage = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[&[bind::buffer(0, &storage)], entries].concat(),
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &binding, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&storage, 0, &readback, 0, size);
        gfx.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            sender.send(result).unwrap()
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        receiver.recv().unwrap().unwrap();
        bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec()
    }

    #[test]
    fn sky_haze_excludes_near_atmospheric_extinction() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let sky = wgsl!("sky_physical");
        let cases = [
            [0.003f32, 8.0, 0.0, 0.0, 5.0, 0.0, 120.0],
            [0.008, 0.0, 0.0, 0.0, 5.0, 0.7, 120.0],
            [0.008, 0.0, 0.0, 0.0, 5.0, -0.7, 120.0],
            [0.003, 10.0, 0.1, 50.0, 20.0, 0.7, 120.0],
            [0.003, 10.0, 100.0, 50.0, -1000.0, 0.1, 120.0],
            [0.003, 200.0, 0.0, 0.0, 5.0, 0.0, 120.0],
        ];
        let body: String = cases
            .iter()
            .enumerate()
            .map(|(i, c)| {
                format!(
                    "sky.atmosphere_params = vec4<f32>({:?}, {:?}, {:?}, {:?});
             atmosphere.fog = vec4<f32>({:?}, 1.0, 1.0, {:?});
             out.values[{i}] = sky_near_haze_transmittance(vec3<f32>(0.0, {:?}, 0.0));\n",
                    c[0], c[1], c[2], c[3], c[6], c[4], c[5],
                )
            })
            .collect();
        let values = evaluate(
            &gfx,
            &format!(
                "struct SkyUniforms {{ atmosphere_params: vec4<f32>, atmosphere_decay: vec4<f32> }}
             struct AtmosphereUniforms {{ fog: vec4<f32> }}
             var<private> sky: SkyUniforms;
             var<private> atmosphere: AtmosphereUniforms;
             {}",
                function(sky, "sky_near_haze_transmittance")
            ),
            &body,
            cases.len(),
        );
        for (c, value) in cases.iter().zip(values) {
            let [density, clearance, inverse_height, offset, eye, ray, reach] = c.map(f64::from);
            let step = reach / 10000.0;
            let optical_depth: f64 = (0..10000)
                .map(|i| {
                    let distance = (f64::from(i) + 0.5) * step;
                    if distance < clearance {
                        return 0.0;
                    }
                    let (ground, falloff) = if inverse_height > 0.0 {
                        (offset, inverse_height)
                    } else {
                        (eye, 1.0 / 7.0)
                    };
                    density * (-(eye + ray * distance - ground).max(0.0) * falloff).exp() * step
                })
                .sum();
            let expected = (-optical_depth * 1.85).exp() as f32;
            assert!(
                value.is_finite() && (value - expected).abs() < 1e-4,
                "{c:?}: {value} against {expected}"
            );
        }
    }

    #[test]
    fn infinite_projection_aligns_froxel_rays_with_screen() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let forward = glam::Vec3::new(0.8, -0.1, 0.5).normalize();
        let sky_view_proj =
            crate::render::depth::perspective_infinite_reverse_z(
                70f32.to_radians(),
                16.0 / 9.0,
                0.1,
            ) * glam::camera::rh::view::look_to_mat4(glam::Vec3::ZERO, forward, glam::Vec3::Y);
        let clip_to_ray = sky_view_proj.inverse();
        let columns = clip_to_ray.to_cols_array();
        let literal = columns
            .iter()
            .map(|value| format!("{value:e}"))
            .collect::<Vec<_>>()
            .join(", ");
        let fog = wgsl!("volumetric_fog");
        let uniforms = wgsl!("fog_uniforms")
            .split_once("struct FogUniforms {")
            .expect("declared")
            .1
            .split_once("\n}\n")
            .expect("closed")
            .0;
        let points = [[0.0f32, 0.0], [0.6, -0.4], [-0.9, 0.9]];
        let values = evaluate(
            &gfx,
            &format!(
                "struct FogUniforms {{{uniforms}\n}}\nvar<private> fog: FogUniforms;\n{}",
                function(fog, "fog_froxel_ray")
            ),
            &format!(
                "fog.clip_to_ray = mat4x4<f32>({literal});
                 let points = array<vec2<f32>, 3>({});
                 for (var i = 0; i < 3; i += 1) {{
                     let ray = fog_froxel_ray(points[i]);
                     out.values[i * 3] = ray.x;
                     out.values[i * 3 + 1] = ray.y;
                     out.values[i * 3 + 2] = ray.z;
                 }}",
                points
                    .iter()
                    .map(|[x, y]| format!("vec2<f32>({x:?}, {y:?})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            9,
        );
        for (index, [x, y]) in points.iter().enumerate() {
            let ray = glam::Vec3::from_slice(&values[index * 3..index * 3 + 3]);
            let near = clip_to_ray.project_point3(glam::Vec3::new(*x, *y, 1.0));
            let expected = near.normalize();
            assert!(
                ray.is_finite() && ray.dot(expected) > 0.999,
                "column {index}: {ray} (expected {expected})"
            );
        }
    }

    #[test]
    fn height_falloff_stays_finite_far_below() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let atmosphere = wgsl!("atmosphere");
        let values = evaluate(
            &gfx,
            &function(atmosphere, "atmosphere_mean_density"),
            "let k = 50.0;
             out.values[0] = atmosphere_mean_density(-500.0, -400.0, k);
             out.values[1] = atmosphere_mean_density(-30000.0, 200.0, k);
             out.values[2] = atmosphere_mean_density(200.0, -30000.0, k);
             out.values[3] = atmosphere_mean_density(0.0, 0.0, k);
             out.values[4] = atmosphere_mean_density(10.0, 10.0, 0.1);
             out.values[5] = atmosphere_mean_density(0.0, 20.0, 0.1);",
            6,
        );
        assert!(values.iter().all(|value| value.is_finite()), "{values:?}");
        assert!(
            (values[0] - 1.0).abs() < 1e-5,
            "full density below the offset"
        );
        assert!(values[1] > 0.99 && values[1] <= 1.0, "{}", values[1]);
        assert!(
            (values[1] - values[2]).abs() < 1e-5,
            "direction does not matter"
        );
        assert!((values[3] - 1.0).abs() < 1e-5);
        assert!((values[4] - (-1.0f32).exp()).abs() < 1e-4);
        let expected = (1.0 - (-2.0f32).exp()) / 2.0;
        assert!(
            (values[5] - expected).abs() < 1e-4,
            "{} vs {expected}",
            values[5]
        );

        let fog = wgsl!("volumetric_fog");
        let volume = fog
            .split_once("struct GpuFogVolume {")
            .expect("declared")
            .1
            .split_once("\n}\n")
            .expect("closed")
            .0;
        let values = evaluate(
            &gfx,
            &format!(
                "struct GpuFogVolume {{{volume}\n}}\n{DENSITY_TEXTURE_STUB}\n{}\n{}\n{}",
                function(fog, "fog_noise_hash"),
                function(fog, "fog_volume_noise"),
                function(fog, "fog_volume_density")
            ),
            "var volume: GpuFogVolume;
             volume.world_to_local = mat4x4<f32>(
                 vec4<f32>(0.1, 0.0, 0.0, 0.0), vec4<f32>(0.0, 0.1, 0.0, 0.0),
                 vec4<f32>(0.0, 0.0, 0.1, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
             volume.albedo_density = vec4<f32>(1.0, 1.0, 1.0, 0.5);
             volume.shape = vec4<f32>(0.0, 0.0, 50.0, 10.0);
             for (var i = 0; i < 64; i += 1) {
                 let y = -30000.0 + f32(i) * 950.0;
                 out.values[i] = fog_volume_density(volume, vec3<f32>(0.0, y, 0.0));
             }",
            64,
        );
        assert!(values.iter().all(|value| value.is_finite()), "{values:?}");
        assert!(values.iter().all(|value| (0.0..=0.5).contains(value)));
    }

    #[test]
    fn noise_breaks_up_volume_density() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let fog = wgsl!("volumetric_fog");
        let volume = fog
            .split_once("struct GpuFogVolume {")
            .expect("declared")
            .1
            .split_once("\n}\n")
            .expect("closed")
            .0;
        let source = format!(
            "struct GpuFogVolume {{{volume}\n}}\n{DENSITY_TEXTURE_STUB}\n{}\n{}\n{}",
            function(fog, "fog_noise_hash"),
            function(fog, "fog_volume_noise"),
            function(fog, "fog_volume_density")
        );
        let sample = |noise: [f32; 4], offset: [f32; 3]| {
            evaluate(
                &gfx,
                &source,
                &format!(
                    "var volume: GpuFogVolume;
                     volume.world_to_local = mat4x4<f32>(
                         vec4<f32>(0.01, 0.0, 0.0, 0.0), vec4<f32>(0.0, 0.01, 0.0, 0.0),
                         vec4<f32>(0.0, 0.0, 0.01, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
                     volume.albedo_density = vec4<f32>(1.0, 1.0, 1.0, 0.4);
                     volume.noise = vec4<f32>({}, {}, {}, {});
                     volume.noise_offset = vec4<f32>({}, {}, {}, 0.0);
                     for (var i = 0; i < 64; i += 1) {{
                         out.values[i] = fog_volume_density(volume, vec3<f32>(f32(i) * 0.37, 1.3, 2.9));
                     }}",
                    noise[0], noise[1], noise[2], noise[3], offset[0], offset[1], offset[2]
                ),
                64,
            )
        };
        let even = sample([0.0; 4], [0.0; 3]);
        assert!(
            even.iter().all(|value| (value - 0.4).abs() < 1e-6),
            "{even:?}"
        );
        let broken = sample([1.0, 0.5, 0.0, 0.0], [0.0; 3]);
        assert!(
            broken.iter().all(|value| (0.0..=0.4).contains(value)),
            "{broken:?}"
        );
        let (low, high) = broken
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        assert!(high - low > 0.1, "it varies: {low}..{high}");
        let drifted = sample([1.0, 0.5, 0.0, 0.0], [3.7, 0.0, 0.0]);
        assert_ne!(drifted, broken, "the offset moves it");
        let wrapped = sample([1.0, 0.5, 0.0, 0.0], [3.7 + 4096.0, -4096.0, 4096.0]);
        let jump = drifted
            .iter()
            .zip(&wrapped)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(jump < 2e-3, "a wrapped drift jumps by {jump}");
    }

    #[test]
    fn history_rounding_is_unbiased() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let source = function(wgsl!("volumetric_fog"), "fog_round_half");
        let count = 256;
        for (near, share) in [(1.0f32, 0.3), (0.04, 0.37), (300.0, 0.6), (2e-5, 0.45)] {
            let base = half::f16::from_f32(near).to_f32();
            let step = 2f32.powi(base.log2().floor().max(-14.0) as i32 - 10);
            let value = base + share * step;
            let rounded = evaluate(
                &gfx,
                &source,
                &format!(
                    "for (var i = 0; i < {count}; i += 1) {{
                         let noise = (f32(i) + 0.5) / {count}.0;
                         out.values[i] = fog_round_half(vec4<f32>(bitcast<f32>({}u)), noise).x;
                     }}",
                    value.to_bits()
                ),
                count,
            );
            let mean = rounded
                .iter()
                .map(|r| half::f16::from_f32(*r).to_f32())
                .sum::<f32>()
                / count as f32;
            let nearest = half::f16::from_f32(value).to_f32();
            assert!((nearest - value).abs() > 0.25 * step);
            assert!(
                (mean - value).abs() < 0.02 * step,
                "{value}: {mean}, {} steps off",
                (mean - value) / step
            );
        }
    }

    #[test]
    fn froxel_lookup_is_smooth_and_unshifted() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let device = &gfx.device;
        let size = wgpu::Extent3d {
            width: 8,
            height: 2,
            depth_or_array_layers: 2,
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let grid = wgsl!("fog_grid");
        let samples = 13;
        let read = |columns: [f32; 8]| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let texels: Vec<u16> = (0..4)
                .flat_map(|_| columns)
                .flat_map(|value| [half::f16::from_f32(value).to_bits(); 4])
                .collect();
            gfx.queue.write_texture(
                texture.as_image_copy(),
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(8 * 8),
                    rows_per_image: Some(2),
                },
                size,
            );
            let view = texture.create_view(&Default::default());
            evaluate_bound(
                &gfx,
                "@group(0) @binding(1) var volume: texture_3d<f32>;\n\
                 @group(0) @binding(2) var linear: sampler;",
                &[bind::view(1, &view), bind::sampler(2, &sampler)],
                &function(grid, "fog_froxels_at"),
                &format!(
                    "for (var i = 0; i < {samples}; i += 1) {{
                         let uv = vec2<f32>((2.5 + f32(i) * 0.25) / 8.0, 0.5);
                         out.values[i] = fog_froxels_at(volume, linear, uv, 0.5).r;
                         out.values[{samples} + i] = textureSampleLevel(volume, linear, vec3<f32>(uv, 0.5), 0.0).r;
                     }}"
                ),
                2 * samples,
            )
        };
        let ramp = read(std::array::from_fn(|i| i as f32 / 8.0));
        for (i, value) in ramp[..samples].iter().enumerate() {
            let expected = (2.0 + i as f32 * 0.25) / 8.0;
            assert!(
                (value - expected).abs() < 2e-3,
                "{i}: {value} vs {expected}"
            );
        }
        let bend = |values: &[f32]| {
            values
                .windows(3)
                .map(|w| (w[0] - 2.0 * w[1] + w[2]).abs() * 16.0)
                .fold(0.0, f32::max)
        };
        let step = read([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert!(bend(&step[samples..]) > 3.0, "{:?}", &step[samples..]);
        assert!(bend(&step[..samples]) < 1.5, "{:?}", &step[..samples]);
    }
}

#[cfg(test)]
mod density_slots {
    use super::*;
    use crate::render::Gfx;

    fn volume_at(x: f32, key: u32) -> GpuFogVolume {
        GpuFogVolume::new(
            &FogVolume::default(),
            glam::Vec3::X * x,
            glam::Quat::IDENTITY,
            glam::Vec3::ONE,
        )
        .with_density_texture(key)
    }

    #[test]
    fn nearest_textures_take_slots() {
        let Ok(mut gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let fog = &mut gfx.volumetric_fog;
        let (device, queue) = (&gfx.device, &gfx.queue);
        for key in 1..=5u32 {
            let density = vec![key as u8 * 50; 8];
            fog.set_density_texture(
                device,
                queue,
                key,
                &asterune_texture::volume::DensityVolume {
                    size: [2, 2, 2],
                    density,
                },
            );
        }
        let mut volumes: Vec<_> = (1..=5u32).map(|key| volume_at(key as f32, key)).collect();
        volumes.push(volume_at(100.0, 9));
        let bound = fog
            .density
            .assign(&mut volumes, glam::Vec3::ZERO)
            .expect("first binding");
        assert_eq!(bound, [1, 2, 3, 4]);
        let slots: Vec<u32> = volumes.iter().map(|volume| volume.texture[0]).collect();
        assert_eq!(slots, [1, 2, 3, 4, 0, 0]);
        assert_eq!(f32::from_bits(volumes[4].texture[3]), 250.0 / 255.0);
        assert_eq!(
            f32::from_bits(volumes[5].texture[3]),
            0.0,
            "not uploaded: nothing"
        );

        let mut volumes: Vec<_> = (1..=5u32).map(|key| volume_at(key as f32, key)).collect();
        let bound = fog
            .density
            .assign(&mut volumes, glam::Vec3::X * 6.0)
            .expect("changed");
        assert_eq!(bound, [5, 2, 3, 4]);
        assert_eq!(fog.density.assign(&mut volumes, glam::Vec3::X * 6.0), None);
    }
}
