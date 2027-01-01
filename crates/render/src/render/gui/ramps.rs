use crate::render::gui::types::{GuiGradient, GuiGradientStop};

pub(super) const RAMP_WIDTH: u32 = 1024;
pub(super) const RAMP_CAPACITY: u32 = 192;
const MAX_RAMP_CAPACITY: u32 = 8192;

pub(super) struct GradientRamps {
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    texture: wgpu::Texture,
    resident: Vec<Option<GuiGradient>>,
}

impl GradientRamps {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let (texture, view) = create_ramp_texture(device, RAMP_CAPACITY);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui_gradient_ramp_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            view,
            sampler,
            texture,
            resident: vec![None; RAMP_CAPACITY as usize],
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    pub(super) fn capacity(&self) -> u32 {
        self.resident.len() as u32
    }

    pub(super) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gradients: &[GuiGradient],
    ) -> bool {
        let mut replaced = false;
        if gradients.len() > self.resident.len() && self.capacity() < MAX_RAMP_CAPACITY {
            let rows = (gradients.len() as u32)
                .next_power_of_two()
                .clamp(RAMP_CAPACITY, MAX_RAMP_CAPACITY);
            let (texture, view) = create_ramp_texture(device, rows);
            self.texture = texture;
            self.view = view;
            self.resident = vec![None; rows as usize];
            replaced = true;
        }
        if gradients.len() > self.resident.len() {
            static WARNED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!(
                    "{} distinct gradients in one frame exceed the {MAX_RAMP_CAPACITY}-row ramp atlas; the rest draw as flat fills",
                    gradients.len()
                );
            }
        }
        let capacity = self.resident.len();
        for (row, gradient) in gradients.iter().take(capacity).enumerate() {
            if self.resident[row].as_ref() == Some(gradient) {
                continue;
            }
            let samples = bake(gradient);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: row as u32,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&samples),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RAMP_WIDTH * 8),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: RAMP_WIDTH,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            self.resident[row] = Some(gradient.clone());
        }
        replaced
    }

    pub(super) fn row_coordinate(row: usize, capacity: u32) -> Option<f32> {
        (row < capacity as usize).then_some((row as f32 + 0.5) / capacity as f32)
    }
}

fn create_ramp_texture(device: &wgpu::Device, rows: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gui_gradient_ramps"),
        size: wgpu::Extent3d {
            width: RAMP_WIDTH,
            height: rows,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

pub(super) fn bake(gradient: &GuiGradient) -> Vec<[u16; 4]> {
    let mut stops = gradient.stops.clone();
    stops.sort_by(|a, b| a.at.total_cmp(&b.at));
    (0..RAMP_WIDTH)
        .map(|sample| {
            let t = sample as f32 / (RAMP_WIDTH - 1) as f32;
            let (color, opacity) = sample_stops(&stops, t);
            [
                half_from_f32(color[0]),
                half_from_f32(color[1]),
                half_from_f32(color[2]),
                half_from_f32(opacity),
            ]
        })
        .collect()
}

fn half_from_f32(value: f32) -> u16 {
    let value = value.clamp(0.0, 1.0);
    if value == 0.0 {
        return 0;
    }
    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127;
    if exponent < -14 {
        let mantissa = (bits & 0x007f_ffff) | 0x0080_0000;
        let shift = (-14 - exponent) as u32 + 13;
        return if shift >= 32 {
            0
        } else {
            ((mantissa + (1 << (shift - 1))) >> shift) as u16
        };
    }
    let mantissa = bits & 0x007f_ffff;
    let rounded = mantissa + 0x0000_0fff + ((mantissa >> 13) & 1);
    let carry = rounded >> 23;
    (((exponent + 15 + carry as i32) as u16) << 10) | ((rounded >> 13) & 0x03ff) as u16
}

fn sample_stops(stops: &[GuiGradientStop], t: f32) -> ([f32; 3], f32) {
    let first = &stops[0];
    if t <= first.at {
        return (first.color, first.opacity);
    }
    let last = &stops[stops.len() - 1];
    if t >= last.at {
        return (last.color, last.opacity);
    }
    let upper = stops
        .iter()
        .position(|stop| stop.at >= t)
        .unwrap_or(stops.len() - 1)
        .max(1);
    let lower = &stops[upper - 1];
    let upper = &stops[upper];
    let span = upper.at - lower.at;
    let mix = if span > f32::EPSILON {
        (t - lower.at) / span
    } else {
        0.0
    };
    let opacity = lower.opacity + (upper.opacity - lower.opacity) * mix;
    let mut color = [0.0; 3];
    for channel in 0..3 {
        let low = lower.color[channel] * lower.opacity;
        let high = upper.color[channel] * upper.opacity;
        let premultiplied = low + (high - low) * mix;
        color[channel] = if opacity > f32::EPSILON {
            premultiplied / opacity
        } else {
            0.0
        };
    }
    (color, opacity)
}
