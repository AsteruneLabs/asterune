use std::path::Path;

use anyhow::{Context, Result};
use glam::Vec3;

pub struct EnvironmentFacts {
    pub sky_level: f32,
    pub sun: Option<Vec3>,
}

const SAMPLE_WIDTH: u32 = 512;

pub fn analyze(path: &Path) -> Result<EnvironmentFacts> {
    let bytes = crate::dependency::read(path)?;
    let texture = crate::texture::ImportedTexture::read(bytes, path.to_string_lossy())?;
    let image = image::load_from_memory(&texture.bytes)
        .with_context(|| format!("reading environment map {}", path.display()))?
        .to_rgb32f();
    let (width, height) = image.dimensions();
    let sample_width = SAMPLE_WIDTH.min(width).max(1);
    let sample_height = (sample_width / 2).max(1).min(height);
    let mut cells = vec![0f32; (sample_width * sample_height) as usize];
    let (step_x, step_y) = (
        width as f32 / sample_width as f32,
        height as f32 / sample_height as f32,
    );
    for (index, cell) in cells.iter_mut().enumerate() {
        let (cx, cy) = (index as u32 % sample_width, index as u32 / sample_width);
        let x0 = (cx as f32 * step_x) as u32;
        let y0 = (cy as f32 * step_y) as u32;
        let x1 = (((cx + 1) as f32 * step_x) as u32).clamp(x0 + 1, width);
        let y1 = (((cy + 1) as f32 * step_y) as u32).clamp(y0 + 1, height);
        let mut sum = 0f32;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = image.get_pixel(x, y).0;
                sum += 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            }
        }
        *cell = sum / ((x1 - x0) * (y1 - y0)) as f32;
    }
    let upper_end = (sample_width * sample_height.div_ceil(2)) as usize;
    let upper: Vec<f32> = cells[..upper_end]
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect();
    let mut sorted = upper.clone();
    sorted.sort_by(f32::total_cmp);
    let sky_level = sorted
        .get(sorted.len() / 2)
        .copied()
        .unwrap_or(1.0)
        .max(1e-6);
    let (brightest, peak) = cells[..upper_end]
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(index, value)| (index, *value))
        .unwrap_or((0, 0.0));
    let sun = (peak > sky_level * 40.0).then(|| {
        let (x, y) = (
            brightest as u32 % sample_width,
            brightest as u32 / sample_width,
        );
        let u = (x as f32 + 0.5) / sample_width as f32;
        let v = (y as f32 + 0.5) / sample_height as f32;
        Vec3::from_array(asterune_texture::equirect::uv_to_direction(u, v))
    });
    Ok(EnvironmentFacts { sky_level, sun })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_map_excludes_bright_ground_from_sun_detection() {
        let path = asterune_testkit::scratch_path("environment.hdr");
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::Rgb32FImage::from_pixel(1, 1, image::Rgb([0.25; 3]))
            .write_to(&mut bytes, image::ImageFormat::Hdr)
            .unwrap();
        asterune_platform::fs::write(&path, bytes.into_inner()).unwrap();
        assert!((analyze(&path).unwrap().sky_level - 0.25).abs() < 0.01);
        let mut map = image::Rgb32FImage::from_pixel(16, 8, image::Rgb([0.25; 3]));
        map.put_pixel(8, 7, image::Rgb([10000.0; 3]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        map.write_to(&mut bytes, image::ImageFormat::Hdr).unwrap();
        asterune_platform::fs::write(&path, bytes.into_inner()).unwrap();
        assert!(analyze(&path).unwrap().sun.is_none());
        asterune_platform::fs::remove_file(path).unwrap();
    }
}
