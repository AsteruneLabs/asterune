use super::pipelines::{mipped_texture, rgba_format};

pub struct StagedTexture {
    view: wgpu::TextureView,
    copy: wgpu::CommandBuffer,
    bytes: usize,
}

impl StagedTexture {
    pub fn new(
        device: &wgpu::Device,
        levels: &[impl std::borrow::Borrow<image::RgbaImage>],
        srgb: bool,
        label: &str,
    ) -> Option<Self> {
        let count = levels.len() as u32;
        let levels: Vec<&image::RgbaImage> = levels.iter().map(|level| level.borrow()).collect();
        let texture = mipped_texture(device, levels.first()?, count, label, rgba_format(srgb));
        let row = |level: &image::RgbaImage| {
            (level.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        };
        let size: u64 = levels
            .iter()
            .map(|level| u64::from(row(level)) * u64::from(level.height()))
            .sum();
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("texture_staging"),
            size,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("texture_copy"),
        });
        {
            let mut mapped = staging.slice(..).get_mapped_range_mut().ok()?;
            let mut at = 0;
            for (mip, level) in levels.iter().enumerate() {
                let (tight, padded) = (level.width() as usize * 4, row(level) as usize);
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: at as u64,
                            bytes_per_row: Some(padded as u32),
                            rows_per_image: Some(level.height()),
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        mip_level: mip as u32,
                        ..texture.as_image_copy()
                    },
                    wgpu::Extent3d {
                        width: level.width(),
                        height: level.height(),
                        depth_or_array_layers: 1,
                    },
                );
                if tight == padded {
                    let level = level.as_raw();
                    mapped.slice(at..at + level.len()).copy_from_slice(level);
                    at += level.len();
                } else {
                    for texels in level.as_raw().chunks_exact(tight) {
                        mapped.slice(at..at + tight).copy_from_slice(texels);
                        at += padded;
                    }
                }
            }
        }
        staging.unmap();
        Some(Self {
            view: texture.create_view(&Default::default()),
            copy: encoder.finish(),
            bytes: size as usize,
        })
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn upload(self, queue: &wgpu::Queue) -> wgpu::TextureView {
        queue.submit([self.copy]);
        self.view
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Gfx;

    #[test]
    fn staged_texture_upload_supports_arbitrary_widths() {
        let Ok(gfx) = Gfx::new_offscreen(16, 16) else {
            eprintln!("skipping: no GPU");
            return;
        };
        let levels: Vec<_> = [(64, 6), (32, 3), (16, 1), (8, 1), (4, 1), (2, 1), (1, 1)]
            .into_iter()
            .enumerate()
            .map(|(mip, (width, height))| {
                image::RgbaImage::from_fn(width, height, |x, y| {
                    image::Rgba([x as u8, y as u8, mip as u8, 200])
                })
            })
            .collect();
        let view = StagedTexture::new(&gfx.device, &levels, false, "staged")
            .expect("memory for a small picture")
            .upload(&gfx.queue);
        let texture = view.texture();
        assert_eq!(texture.mip_level_count(), levels.len() as u32);
        let source = "
            @group(0) @binding(0) var picture: texture_2d<f32>;
            @group(0) @binding(1) var<storage, read_write> texels: array<u32>;
            @compute @workgroup_size(1) fn main() {
                var at = 0u;
                for (var mip = 0u; mip < textureNumLevels(picture); mip++) {
                    let size = textureDimensions(picture, mip);
                    for (var i = 0u; i < size.x * size.y; i++) {
                        let texel = textureLoad(picture, vec2(i % size.x, i / size.x), mip);
                        texels[at] = pack4x8unorm(texel);
                        at++;
                    }
                }
            }";
        let module = gfx
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = gfx
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                cache: None,
            });
        let expected: Vec<u8> = levels
            .iter()
            .flat_map(|level| level.as_raw().iter().copied())
            .collect();
        let size = expected.len() as u64;
        let texels = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: texels.as_entire_binding(),
                },
            ],
        });
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let read = crate::render::buffers::readback(&gfx.device, "texels", size);
        encoder.copy_buffer_to_buffer(&texels, 0, &read, 0, size);
        gfx.queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(&*read.slice(..).get_mapped_range().unwrap(), &expected[..]);
    }
}
