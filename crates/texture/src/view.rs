use std::sync::OnceLock;

pub type Texel = [f32; 4];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Channel {
    Rgb,
    Rgba,
    R,
    G,
    B,
    A,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub channel: Channel,
    pub exposure: f32,
    pub tiled: bool,
}

pub fn to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

const STEPS: usize = 65_535;

struct Curve(Vec<f32>);

impl Curve {
    fn of(curve: impl Fn(f32) -> f32) -> Self {
        Self(
            (0..=STEPS)
                .map(|step| curve(step as f32 / STEPS as f32))
                .collect(),
        )
    }

    fn at(&self, value: f32) -> f32 {
        let at = value.clamp(0.0, 1.0) * STEPS as f32;
        let step = (at as usize).min(STEPS - 1);
        let along = at - step as f32;
        self.0[step] + (self.0[step + 1] - self.0[step]) * along
    }
}

fn linear_curve() -> &'static Curve {
    static CURVE: OnceLock<Curve> = OnceLock::new();
    CURVE.get_or_init(|| Curve::of(to_linear))
}

fn srgb_curve() -> &'static Curve {
    static CURVE: OnceLock<Curve> = OnceLock::new();
    CURVE.get_or_init(|| Curve::of(to_srgb))
}

pub fn unorm8(rgba: &[u8]) -> Vec<Texel> {
    let unit: [f32; 256] = std::array::from_fn(|value| value as f32 / 255.0);
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|texel| texel.map(|channel| unit[channel as usize]))
        .collect()
}

fn texel(width: u32, height: u32, texels: &[Texel], x: u32, y: u32) -> Texel {
    texels[(y.min(height - 1) * width + x.min(width - 1)) as usize]
}

pub fn halve(width: u32, height: u32, hdr: bool, texels: &[Texel]) -> (u32, u32, Vec<Texel>) {
    let (half_width, half_height) = ((width / 2).max(1), (height / 2).max(1));
    let (linear, srgb) = (linear_curve(), srgb_curve());
    let mut out = Vec::with_capacity((half_width * half_height) as usize);
    for y in 0..half_height {
        for x in 0..half_width {
            let mut sum = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let texel = texel(width, height, texels, x * 2 + dx, y * 2 + dy);
                for channel in 0..4 {
                    let value = if hdr || channel == 3 {
                        texel[channel]
                    } else {
                        linear.at(texel[channel])
                    };
                    sum[channel] += value * 0.25;
                }
            }
            if !hdr {
                for value in &mut sum[..3] {
                    *value = srgb.at(*value);
                }
            }
            out.push(sum);
        }
    }
    (half_width, half_height, out)
}

pub fn present(
    width: u32,
    height: u32,
    hdr: bool,
    texels: &[Texel],
    look: Look,
    limit: u32,
) -> (u32, u32, Vec<u8>) {
    let scale = (width.max(height) as f32 / limit.max(1) as f32).max(1.0);
    let tile_w = ((width as f32 / scale).round() as u32).max(1);
    let tile_h = ((height as f32 / scale).round() as u32).max(1);
    let copies = if look.tiled { 2 } else { 1 };
    let (out_w, out_h) = (tile_w * copies, tile_h * copies);
    let gain = 2f32.powf(look.exposure);
    let shown = if hdr {
        None
    } else {
        let linear = linear_curve();
        Some(Curve::of(|value| to_srgb(linear.at(value) * gain)))
    };
    let srgb = srgb_curve();
    let show = |value: f32| match &shown {
        Some(curve) => curve.at(value),
        None => srgb.at(value * gain),
    };
    let columns: Vec<u32> = (0..tile_w)
        .map(|x| ((x as f32 + 0.5) * scale) as u32)
        .collect();
    let mut out = Vec::with_capacity((out_w * out_h * 4) as usize);
    for y in 0..out_h {
        let sy = (((y % tile_h) as f32 + 0.5) * scale) as u32;
        let row = sy.min(height - 1) * width;
        for x in 0..out_w {
            let sx = columns[(x % tile_w) as usize].min(width - 1);
            let texel = texels[(row + sx) as usize];
            let rgb = match look.channel {
                Channel::Rgb | Channel::Rgba => [show(texel[0]), show(texel[1]), show(texel[2])],
                Channel::R => [show(texel[0]); 3],
                Channel::G => [show(texel[1]); 3],
                Channel::B => [show(texel[2]); 3],
                Channel::A => [texel[3].clamp(0.0, 1.0); 3],
            };
            let rgb = if look.channel == Channel::Rgba {
                let alpha = texel[3].clamp(0.0, 1.0);
                let check = if ((x / 8) + (y / 8)).is_multiple_of(2) {
                    0.42
                } else {
                    0.58
                };
                rgb.map(|value| value * alpha + check * (1.0 - alpha))
            } else {
                rgb
            };
            out.extend(rgb.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8));
            out.push(255);
        }
    }
    (out_w, out_h, out)
}

pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Raster {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width * height * 4) as usize],
        }
    }

    pub fn blend(&mut self, x: i64, y: i64, colour: [u8; 4]) {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return;
        }
        let at = ((y as u32 * self.width + x as u32) * 4) as usize;
        let pixel = &mut self.pixels[at..at + 4];
        if colour[3] == 255 || pixel[3] == 0 {
            pixel.copy_from_slice(&colour);
            return;
        }
        let alpha = f32::from(colour[3]) / 255.0;
        let under_alpha = f32::from(pixel[3]) / 255.0;
        let out_alpha = alpha + under_alpha * (1.0 - alpha);
        for channel in 0..3 {
            let under = f32::from(pixel[channel]) * under_alpha * (1.0 - alpha);
            pixel[channel] =
                ((f32::from(colour[channel]) * alpha + under) / out_alpha).round() as u8;
        }
        pixel[3] = (out_alpha * 255.0).round() as u8;
    }

    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], colour: [u8; 4], thick: bool) {
        let (a, b) = (a.map(f32::floor), b.map(f32::floor));
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).max(1.0);
        let (w, h) = (self.width as f32, self.height as f32);
        if (a[0] < -1.0 && b[0] < -1.0)
            || (a[1] < -1.0 && b[1] < -1.0)
            || (a[0] > w && b[0] > w)
            || (a[1] > h && b[1] > h)
        {
            return;
        }
        for step in 0..=steps as usize {
            let t = step as f32 / steps;
            let x = (a[0] + (b[0] - a[0]) * t).round() as i64;
            let y = (a[1] + (b[1] - a[1]) * t).round() as i64;
            self.blend(x, y, colour);
            if thick {
                self.blend(x + 1, y, colour);
                self.blend(x, y + 1, colour);
            }
        }
    }

    pub fn fill_polygon(&mut self, corners: &[[f32; 2]], colour: [u8; 4]) {
        let (min, max) =
            corners
                .iter()
                .fold(([f32::MAX; 2], [f32::MIN; 2]), |(min, max), point| {
                    (
                        [min[0].min(point[0]), min[1].min(point[1])],
                        [max[0].max(point[0]), max[1].max(point[1])],
                    )
                });
        let (y0, y1) = (
            min[1].floor().max(0.0) as u32,
            (max[1].ceil().max(0.0) as u32).min(self.height),
        );
        let (x0, x1) = (
            min[0].floor().max(0.0) as u32,
            (max[0].ceil().max(0.0) as u32).min(self.width),
        );
        for y in y0..y1 {
            for x in x0..x1 {
                if inside(corners, [x as f32 + 0.5, y as f32 + 0.5]) {
                    self.blend(i64::from(x), i64::from(y), colour);
                }
            }
        }
    }
}

pub fn inside(corners: &[[f32; 2]], point: [f32; 2]) -> bool {
    let mut odd = false;
    let mut j = corners.len().wrapping_sub(1);
    for i in 0..corners.len() {
        let (a, b) = (corners[i], corners[j]);
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
        j = i;
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_tables_match_curves() {
        for step in 0..=1000 {
            let value = step as f32 / 1000.0;
            assert!(
                (linear_curve().at(value) - to_linear(value)).abs() < 1e-5,
                "{value}"
            );
            assert!(
                (srgb_curve().at(value) - to_srgb(value)).abs() < 1e-4,
                "{value}"
            );
        }
        for value in 0..=255u8 {
            let unit = f32::from(value) / 255.0;
            assert_eq!(
                linear_curve().at(unit),
                to_linear(unit),
                "8-bit values land on steps"
            );
        }
    }

    #[test]
    fn blend_over_matches_straight_alpha() {
        let mut raster = Raster::new(1, 1);
        raster.blend(0, 0, [255, 0, 0, 128]);
        assert_eq!(&raster.pixels[..], &[255, 0, 0, 128]);
        raster.blend(0, 0, [0, 0, 255, 128]);
        assert_eq!(&raster.pixels[..], &[85, 0, 170, 192]);
    }
}
