pub use asterune_project_assets::{ColorLut, builtin_lut};

pub(super) fn upload(
    lut: &ColorLut,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("color_grading_lut"),
        size: wgpu::Extent3d {
            width: lut.size,
            height: lut.size,
            depth_or_array_layers: lut.size,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let texels: Vec<u16> = lut
        .entries
        .iter()
        .flat_map(|[r, g, b]| [*r, *g, *b, 1.0].map(|value| half_bits(value.clamp(0.0, 64.0))))
        .collect();
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&texels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(lut.size * 8),
            rows_per_image: Some(lut.size),
        },
        texture.size(),
    );
    texture.create_view(&Default::default())
}

pub(super) fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x007f_ffff;
    if value == 0.0 || exponent <= 0 {
        return sign;
    }
    if exponent >= 31 {
        return sign | 0x7c00;
    }
    let rounded = mantissa + 0x0000_1000;
    let (exponent, mantissa) = if rounded & 0x0080_0000 != 0 {
        (exponent + 1, 0)
    } else {
        (exponent, rounded >> 13)
    };
    sign | ((exponent as u16) << 10) | (mantissa as u16 & 0x03ff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_bits_encoding() {
        assert_eq!(half_bits(1.0), 0x3c00);
        assert_eq!(half_bits(0.5), 0x3800);
        assert_eq!(half_bits(0.0), 0);
        assert_eq!(half_bits(2.0), 0x4000);
    }
}
