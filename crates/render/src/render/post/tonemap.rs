use crate::assets::textures::display::TONY_MC_MAPFACE;
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::post::local_exposure::{LocalExposure, LocalExposureSettings, grid_shape};
use crate::render::{bind, buffers};
pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct TonemapUniform {
    params: [f32; 4],
    local: [f32; 4],
    local_grid: [f32; 4],
    white_balance: [[f32; 4]; 3],
    world: [f32; 4],
}

pub(crate) fn white_balance(kelvin: f32, tint: f32) -> glam::Mat3 {
    use asterune_runtime::instance::LightComponent as Light;
    use glam::{Mat3, Vec2, Vec3};
    const TINT_DUV: f32 = 0.02;
    const CAT16: Mat3 = Mat3::from_cols_array(&[
        0.401_288, -0.250_268, -0.002_079, 0.650_173, 1.204_414, 0.048_952, -0.051_461, 0.045_854,
        0.953_127,
    ]);
    const XYZ_FROM_RGB: Mat3 = Mat3::from_cols_array(&[
        0.412_456_4,
        0.212_672_9,
        0.019_333_9,
        0.357_576_1,
        0.715_152_2,
        0.119_192,
        0.180_437_5,
        0.072_175,
        0.950_304_1,
    ]);
    let neutral = Light::NEUTRAL_TEMPERATURE;
    let kelvin = if kelvin.is_finite() {
        kelvin.clamp(1000.0, 15_000.0)
    } else {
        neutral
    };
    let tint = if tint.is_finite() {
        tint.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    if kelvin == neutral && tint == 0.0 {
        return Mat3::IDENTITY;
    }
    let at = |k: f32| Vec2::from_array(Light::planckian_uv(k));
    let along = at(kelvin + 1.0) - at(kelvin - 1.0);
    let toward_green = Vec2::new(along.y, -along.x).normalize_or_zero();
    let source = at(kelvin) + toward_green * tint * TINT_DUV;
    let rgb = |uv: Vec2| Vec3::from_array(Light::uv_to_linear_rgb(uv.to_array()));
    let cones = |uv: Vec2| CAT16 * XYZ_FROM_RGB * rgb(uv);
    let adapt = Mat3::from_diagonal(cones(at(neutral)) / cones(source).max(Vec3::splat(1e-6)));
    let to_cones = CAT16 * XYZ_FROM_RGB;
    let in_rgb = to_cones.inverse() * adapt * to_cones;
    let reference = rgb(at(neutral));
    let balance = Mat3::from_diagonal(reference.recip()) * in_rgb * Mat3::from_diagonal(reference);
    let luminance = Vec3::new(0.2126, 0.7152, 0.0722).dot(balance * Vec3::ONE);
    balance * (1.0 / luminance.max(1e-4))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tonemapper {
    #[default]
    Neutral,
    AgX,
    Aces,
    TonyMcMapface,
    None,
}

impl Tonemapper {
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::AgX,
            2 => Self::Aces,
            3 => Self::TonyMcMapface,
            4 => Self::None,
            _ => Self::Neutral,
        }
    }

    pub(crate) fn shader_index(self) -> f32 {
        match self {
            Self::Neutral => 0.0,
            Self::AgX => 1.0,
            Self::Aces => 2.0,
            Self::TonyMcMapface => 3.0,
            Self::None => 4.0,
        }
    }
}

pub(crate) struct DisplayTables {
    tony_mc_mapface: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

impl DisplayTables {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let volume =
            decode_ktx2_volume(TONY_MC_MAPFACE).expect("the embedded Tony McMapface table decodes");
        let format = volume
            .texture_format()
            .expect("the embedded Tony McMapface table is in a format the table reader knows");
        let size = wgpu::Extent3d {
            width: volume.width,
            height: volume.height,
            depth_or_array_layers: volume.depth,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tony_mc_mapface_table"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            texture.as_image_copy(),
            &volume.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * volume.width),
                rows_per_image: Some(volume.height),
            },
            size,
        );
        Self {
            tony_mc_mapface: texture.create_view(&Default::default()),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("display_table_sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
        [
            layout::texture(4, wgpu::ShaderStages::FRAGMENT).d3(),
            layout::sampler(5, wgpu::ShaderStages::FRAGMENT),
        ]
    }

    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 2] {
        [
            bind::view(4, &self.tony_mc_mapface),
            bind::sampler(5, &self.sampler),
        ]
    }
}

pub(crate) struct Ktx2Volume {
    pub(crate) width: u32,
    pub(crate) height: u32,
    depth: u32,
    vk_format: u32,
    pub(crate) bytes: Vec<u8>,
}

impl Ktx2Volume {
    pub(crate) fn texture_format(&self) -> Option<wgpu::TextureFormat> {
        match self.vk_format {
            123 => Some(wgpu::TextureFormat::Rgb9e5Ufloat),
            97 => Some(wgpu::TextureFormat::Rgba16Float),
            _ => None,
        }
    }
}

pub(crate) fn decode_ktx2_volume(file: &[u8]) -> Result<Ktx2Volume, String> {
    const IDENTIFIER: [u8; 12] = [
        0xAB, b'K', b'T', b'X', b' ', b'2', b'0', 0xBB, b'\r', b'\n', 0x1A, b'\n',
    ];
    const ZSTD: u32 = 2;
    let u32_at = |at: usize| -> Result<u32, String> {
        file.get(at..at + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .ok_or_else(|| "the file ends inside its header".to_owned())
    };
    let u64_at = |at: usize| -> Result<usize, String> {
        file.get(at..at + 8)
            .map(|bytes| u64::from_le_bytes(bytes.try_into().expect("eight bytes")) as usize)
            .ok_or_else(|| "the file ends inside its level index".to_owned())
    };
    if file.get(..12) != Some(&IDENTIFIER[..]) {
        return Err("not a KTX2 file".to_owned());
    }
    let vk_format = u32_at(12)?;
    let (width, height, depth) = (u32_at(20)?, u32_at(24)?, u32_at(28)?.max(1));
    let supercompression = u32_at(44)?;
    let (offset, length, uncompressed) = (u64_at(80)?, u64_at(88)?, u64_at(96)?);
    let level = file
        .get(offset..offset + length)
        .ok_or_else(|| "level zero lies outside the file".to_owned())?;
    let bytes = match supercompression {
        0 => level.to_vec(),
        ZSTD => zstd::bulk::decompress(level, uncompressed).map_err(|error| error.to_string())?,
        other => return Err(format!("supercompression scheme {other} is not supported")),
    };
    Ok(Ktx2Volume {
        width,
        height,
        depth,
        vk_format,
        bytes,
    })
}

pub(crate) struct Tonemap {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    history_pipeline: Option<wgpu::RenderPipeline>,
    history_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    pub(crate) tables: DisplayTables,
    bind_groups: [wgpu::BindGroup; 2],
    history_bind_groups: Option<[[wgpu::BindGroup; 2]; 2]>,
}

impl Tonemap {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
        scene_view: &wgpu::TextureView,
        adapted_views: [&wgpu::TextureView; 2],
        local: &LocalExposure,
    ) -> Self {
        let [grid, blurred, local_sampler] = LocalExposure::layout_entries();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tonemap_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT),
                DisplayTables::layout_entries()[0],
                DisplayTables::layout_entries()[1],
                grid,
                blurred,
                local_sampler,
            ],
        });
        let tables = DisplayTables::new(device, queue);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tonemap_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = buffers::uniform(
            device,
            "tonemap_uniform",
            std::mem::size_of::<TonemapUniform>() as u64,
        );
        let bind_groups = adapted_views.map(|adapted| {
            create_bind_group(
                device, &layout, &sampler, &uniform, &tables, scene_view, adapted, local,
            )
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "tonemap_shader",
            wgsl_join!(wgsl!("post/tonemap_curve"), wgsl!("post/tonemap")),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tonemap_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tonemap_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: output_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let history_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tonemap_history_bgl"),
            entries: &[
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT),
                DisplayTables::layout_entries()[0],
                DisplayTables::layout_entries()[1],
                layout::texture(9, wgpu::ShaderStages::FRAGMENT).uint(),
                layout::texture(10, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let history_pipeline = (!crate::render::builtin_shaders::overridden()).then(|| {
            let history_pipeline_layout =
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("tonemap_history_layout"),
                    bind_group_layouts: &[Some(&history_layout)],
                    immediate_size: 0,
                });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tonemap_history_pipeline"),
                layout: Some(&history_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_history"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: output_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        });
        Self {
            pipeline,
            layout,
            history_pipeline,
            history_layout,
            sampler,
            uniform,
            tables,
            bind_groups,
            history_bind_groups: None,
        }
    }

    pub(crate) fn rebind(
        &mut self,
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        adapted_views: [&wgpu::TextureView; 2],
        local: &LocalExposure,
    ) {
        self.bind_groups = adapted_views.map(|adapted| {
            create_bind_group(
                device,
                &self.layout,
                &self.sampler,
                &self.uniform,
                &self.tables,
                scene_view,
                adapted,
                local,
            )
        });
    }

    pub(crate) fn supports_history(&self) -> bool {
        self.history_pipeline.is_some()
    }

    pub(crate) fn clear_history_bind_groups(&mut self) {
        self.history_bind_groups = None;
    }

    pub(crate) fn ensure_history_bind_groups(
        &mut self,
        device: &wgpu::Device,
        history_views: [&wgpu::TextureView; 2],
        dilated: &wgpu::TextureView,
        adapted_views: [&wgpu::TextureView; 2],
    ) {
        if self.history_bind_groups.is_some() {
            return;
        }
        self.history_bind_groups = Some(history_views.map(|history_view| {
            adapted_views.map(|adapted_view| {
                let [table, table_sampler] = self.tables.entries();
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tonemap_history_bg"),
                    layout: &self.history_layout,
                    entries: &[
                        bind::sampler(1, &self.sampler),
                        bind::buffer(2, &self.uniform),
                        bind::view(3, adapted_view),
                        table,
                        table_sampler,
                        bind::view(9, history_view),
                        bind::view(10, dilated),
                    ],
                })
            })
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_history(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        exposure: f32,
        automatic: bool,
        adapted_index: usize,
        history_index: usize,
        sharpen_scale: f32,
        moving_frames: f32,
        world: [f32; 4],
        tonemapper: Tonemapper,
        white_balance: glam::Mat3,
    ) {
        let Some(pipeline) = &self.history_pipeline else {
            return;
        };
        let Some(bind_groups) = &self.history_bind_groups else {
            return;
        };
        let column = |c: glam::Vec3| c.extend(0.0).to_array();
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&TonemapUniform {
                params: [
                    exposure.max(0.0),
                    tonemapper.shader_index(),
                    if automatic { 1.0 } else { 0.0 },
                    sharpen_scale,
                ],
                local: [moving_frames, 0.0, 0.0, 0.0],
                local_grid: [32.0, 1.0, 1.0, 0.0],
                white_balance: [
                    column(white_balance.x_axis),
                    column(white_balance.y_axis),
                    column(white_balance.z_axis),
                ],
                world,
            }),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tonemap_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("tonemap_pass"),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_groups[history_index][adapted_index], &[]);
        pass.draw(0..3, 0..1);
    }

    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        exposure: f32,
        automatic: bool,
        adapted_index: usize,
        sharpness: f32,
        tonemapper: Tonemapper,
        local: Option<(LocalExposureSettings, (u32, u32))>,
        white_balance: glam::Mat3,
    ) {
        let column = |c: glam::Vec3| c.extend(0.0).to_array();
        let (local_settings, local_grid) = match local {
            Some((settings, (width, height))) => {
                let (cell, columns, rows) = grid_shape(width, height);
                (settings, [cell as f32, columns as f32, rows as f32, 1.0])
            }
            None => (LocalExposureSettings::OFF, [32.0, 1.0, 1.0, 0.0]),
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&TonemapUniform {
                params: [
                    exposure.max(0.0),
                    tonemapper.shader_index(),
                    if automatic { 1.0 } else { 0.0 },
                    sharpness.clamp(0.0, 1.0),
                ],
                local: [
                    local_settings.highlight_contrast.clamp(0.0, 2.0),
                    local_settings.shadow_contrast.clamp(0.0, 2.0),
                    local_settings.detail.clamp(0.0, 4.0),
                    local_settings.blurred_blend.clamp(0.0, 1.0),
                ],
                local_grid,
                white_balance: [
                    column(white_balance.x_axis),
                    column(white_balance.y_axis),
                    column(white_balance.z_axis),
                ],
                world: [0.0; 4],
            }),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tonemap_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("tonemap_pass"),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_groups[adapted_index], &[]);
        pass.draw(0..3, 0..1);
    }
}

#[allow(clippy::too_many_arguments)]
fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    uniform: &wgpu::Buffer,
    tables: &DisplayTables,
    scene_view: &wgpu::TextureView,
    adapted_view: &wgpu::TextureView,
    local: &LocalExposure,
) -> wgpu::BindGroup {
    let [table, table_sampler] = tables.entries();
    let [grid, blurred, local_sampler] = local.entries();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tonemap_bg"),
        layout,
        entries: &[
            bind::view(0, scene_view),
            bind::sampler(1, sampler),
            bind::buffer(2, uniform),
            bind::view(3, adapted_view),
            table,
            table_sampler,
            grid,
            blurred,
            local_sampler,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tony_mc_mapface_lut_format() {
        let volume =
            decode_ktx2_volume(crate::assets::textures::display::TONY_MC_MAPFACE).expect("decodes");
        assert_eq!(
            volume.texture_format(),
            Some(wgpu::TextureFormat::Rgb9e5Ufloat)
        );
        assert_eq!((volume.width, volume.height, volume.depth), (48, 48, 48));
        assert_eq!(volume.bytes.len(), 48 * 48 * 48 * 4);
    }

    #[test]
    fn non_ktx2_rejected() {
        assert!(decode_ktx2_volume(b"definitely not a texture").is_err());
    }

    #[test]
    fn white_balance_neutralizes_matching_temperature() {
        use asterune_runtime::instance::LightComponent;
        for kelvin in [1900.0, 3200.0, 5000.0, 9000.0] {
            let light = glam::Vec3::from_array(LightComponent::temperature_gain(kelvin));
            let shown = white_balance(kelvin, 0.0) * light;
            let spread = shown.max_element() / shown.min_element();
            assert!(spread < 1.002, "{kelvin} K shows as {shown}");
            let unbalanced = light.max_element() / light.min_element();
            assert!(unbalanced > 1.05, "{kelvin} K is already grey: {light}");
        }
    }

    #[test]
    fn white_balance_is_identity_at_6500k_and_preserves_gray_luminance() {
        assert_eq!(white_balance(6500.0, 0.0), glam::Mat3::IDENTITY);
        let luminance = glam::Vec3::new(0.2126, 0.7152, 0.0722);
        for (kelvin, tint) in [(2500.0, 0.0), (11000.0, 0.5), (6500.0, -1.0)] {
            let grey = white_balance(kelvin, tint) * glam::Vec3::splat(0.18);
            assert!(
                (luminance.dot(grey) - 0.18).abs() < 1e-4,
                "{kelvin} K {tint}: {grey}"
            );
        }
    }

    #[test]
    fn white_balance_directions_match_camera() {
        let grey = glam::Vec3::splat(0.5);
        let tungsten = white_balance(3200.0, 0.0) * grey;
        assert!(
            tungsten.z > tungsten.y && tungsten.y > tungsten.x,
            "{tungsten}"
        );
        let shade = white_balance(9000.0, 0.0) * grey;
        assert!(shade.x > shade.y && shade.y > shade.z, "{shade}");
        let fluorescent = white_balance(6500.0, 0.5) * grey;
        assert!(
            fluorescent.y < fluorescent.x && fluorescent.y < fluorescent.z,
            "{fluorescent}"
        );
    }

    #[test]
    fn tonemappers_have_shader_index() {
        for (name, value) in asterune_core_types::enums::TONEMAPPERS {
            let tonemapper = Tonemapper::from_wire(*value as u8);
            assert_eq!(tonemapper.shader_index(), *value as f32, "{name}");
        }
    }
}
