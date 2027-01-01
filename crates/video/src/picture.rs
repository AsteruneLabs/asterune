use rayon::prelude::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChromaLayout {
    I400,
    I420,
    I422,
    I444,
}

impl ChromaLayout {
    fn shifts(self) -> (u32, u32) {
        match self {
            Self::I400 | Self::I444 => (0, 0),
            Self::I420 => (1, 1),
            Self::I422 => (1, 0),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
    Identity,
}

impl Matrix {
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Identity),
            1 => Some(Self::Bt709),
            5 | 6 => Some(Self::Bt601),
            9 | 10 => Some(Self::Bt2020),
            _ => None,
        }
    }

    pub fn guess(width: u32, height: u32) -> Self {
        if width >= 1280 || height > 576 {
            Self::Bt709
        } else {
            Self::Bt601
        }
    }

    fn coefficients(self) -> (f32, f32) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 | Self::Identity => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Plane {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

#[inline]
fn at<T: Copy + Into<f32>>(plane: &[T], index: usize) -> f32 {
    plane.get(index).map_or(0.0, |sample| (*sample).into())
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    pub layout: ChromaLayout,
    pub bit_depth: u8,
    pub planes: [Plane; 3],
    pub strides: [usize; 3],
    pub matrix: Matrix,
    pub full_range: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Converter {
    y_offset: f32,
    y_scale: f32,
    c_offset: f32,
    c_scale: f32,
    kr: f32,
    kb: f32,
    identity: bool,
}

impl Converter {
    fn new(picture: &Picture) -> Self {
        let unit = f32::from(1u16 << (picture.bit_depth.clamp(8, 16) - 8));
        let max = f32::from(((1u32 << picture.bit_depth.clamp(8, 16)) - 1) as u16);
        let (y_offset, y_scale, c_scale) =
            if picture.full_range || picture.matrix == Matrix::Identity {
                (0.0, 1.0 / max, 1.0 / max)
            } else {
                (16.0 * unit, 1.0 / (219.0 * unit), 1.0 / (224.0 * unit))
            };
        let (kr, kb) = picture.matrix.coefficients();
        Self {
            y_offset,
            y_scale,
            c_offset: 128.0 * unit,
            c_scale,
            kr,
            kb,
            identity: picture.matrix == Matrix::Identity,
        }
    }

    #[inline]
    fn rgb(&self, y: f32, cb: f32, cr: f32) -> [u8; 3] {
        if self.identity {
            let g = (y - self.y_offset) * self.y_scale;
            let b = cb * self.c_scale;
            let r = cr * self.c_scale;
            return [byte(r), byte(g), byte(b)];
        }
        let y = (y - self.y_offset) * self.y_scale;
        let cb = (cb - self.c_offset) * self.c_scale;
        let cr = (cr - self.c_offset) * self.c_scale;
        let r = y + 2.0 * (1.0 - self.kr) * cr;
        let b = y + 2.0 * (1.0 - self.kb) * cb;
        let g = (y - self.kr * r - self.kb * b) / (1.0 - self.kr - self.kb);
        [byte(r), byte(g), byte(b)]
    }
}

#[inline]
fn byte(value: f32) -> u8 {
    (value * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

impl Picture {
    pub fn to_rgba(&self, width: u32, height: u32) -> Frame {
        let width = width.clamp(1, self.width.max(1));
        let height = height.clamp(1, self.height.max(1));
        let pixels = match &self.planes {
            [Plane::U8(y), Plane::U8(cb), Plane::U8(cr)] => self.convert(y, cb, cr, width, height),
            [Plane::U16(y), Plane::U16(cb), Plane::U16(cr)] => {
                self.convert(y, cb, cr, width, height)
            }
            [Plane::U8(y), ..] => self.convert::<u8>(y, &[], &[], width, height),
            [Plane::U16(y), ..] => self.convert::<u16>(y, &[], &[], width, height),
        };
        Frame {
            pts: self.pts,
            width,
            height,
            pixels,
        }
    }

    fn convert<T: Copy + Into<f32> + Sync>(
        &self,
        luma: &[T],
        blue: &[T],
        red: &[T],
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let converter = Converter::new(self);
        let (sx, sy) = self.layout.shifts();
        let greyscale = self.layout == ChromaLayout::I400 || blue.is_empty() || red.is_empty();
        let neutral = converter.c_offset;
        let row_bytes = width as usize * 4;
        let [luma_stride, chroma_stride, _] = self.strides;
        if width == self.width && height == self.height {
            pixels
                .par_chunks_mut(row_bytes)
                .enumerate()
                .for_each(|(y, row)| {
                    let luma_row = y * luma_stride;
                    let chroma_row = (y >> sy) * chroma_stride;
                    for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let (cb, cr) = if greyscale {
                            (neutral, neutral)
                        } else {
                            let index = chroma_row + (x >> sx);
                            (at(blue, index), at(red, index))
                        };
                        let [r, g, b] = converter.rgb(at(luma, luma_row + x), cb, cr);
                        *out = [r, g, b, 255];
                    }
                });
            return pixels;
        }
        let scale_x = self.width as f32 / width as f32;
        let scale_y = self.height as f32 / height as f32;
        let taps: &[(f32, f32)] = if scale_x > 2.0 || scale_y > 2.0 {
            &[(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)]
        } else {
            &[(0.0, 0.0)]
        };
        let count = taps.len() as f32;
        let luma_size = (self.width as usize, self.height as usize);
        let chroma_size = (
            (self.width as usize).div_ceil(1 << sx),
            (self.height as usize).div_ceil(1 << sy),
        );
        let (chroma_x, chroma_y) = ((1u32 << sx) as f32, (1u32 << sy) as f32);
        pixels
            .par_chunks_mut(row_bytes)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (mut sum_y, mut sum_b, mut sum_r) = (0.0, 0.0, 0.0);
                    for (dx, dy) in taps {
                        let fx = (x as f32 + 0.5 + dx) * scale_x;
                        let fy = (y as f32 + 0.5 + dy) * scale_y;
                        sum_y += bilinear(luma, luma_stride, luma_size, fx, fy);
                        if !greyscale {
                            let (cx, cy) = (fx / chroma_x, fy / chroma_y);
                            sum_b += bilinear(blue, chroma_stride, chroma_size, cx, cy);
                            sum_r += bilinear(red, chroma_stride, chroma_size, cx, cy);
                        }
                    }
                    let (cb, cr) = if greyscale {
                        (neutral, neutral)
                    } else {
                        (sum_b / count, sum_r / count)
                    };
                    let [r, g, b] = converter.rgb(sum_y / count, cb, cr);
                    *out = [r, g, b, 255];
                }
            });
        pixels
    }
}

#[inline]
fn bilinear<T: Copy + Into<f32>>(
    plane: &[T],
    stride: usize,
    size: (usize, usize),
    fx: f32,
    fy: f32,
) -> f32 {
    let x = (fx - 0.5).clamp(0.0, (size.0.max(1) - 1) as f32);
    let y = (fy - 0.5).clamp(0.0, (size.1.max(1) - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = (
        (x0 + 1).min(size.0.max(1) - 1),
        (y0 + 1).min(size.1.max(1) - 1),
    );
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let top = at(plane, y0 * stride + x0) * (1.0 - tx) + at(plane, y0 * stride + x1) * tx;
    let bottom = at(plane, y1 * stride + x0) * (1.0 - tx) + at(plane, y1 * stride + x1) * tx;
    top * (1.0 - ty) + bottom * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(y: u8, cb: u8, cr: u8, matrix: Matrix, full_range: bool) -> Picture {
        Picture {
            pts: 0.0,
            width: 4,
            height: 4,
            layout: ChromaLayout::I420,
            bit_depth: 8,
            planes: [
                Plane::U8(vec![y; 16]),
                Plane::U8(vec![cb; 4]),
                Plane::U8(vec![cr; 4]),
            ],
            strides: [4, 2, 2],
            matrix,
            full_range,
        }
    }

    #[test]
    fn limited_range_black_and_white_reach_ends() {
        let black = flat(16, 128, 128, Matrix::Bt709, false).to_rgba(4, 4);
        assert_eq!(&black.pixels[..4], &[0, 0, 0, 255]);
        let white = flat(235, 128, 128, Matrix::Bt709, false).to_rgba(4, 4);
        assert_eq!(&white.pixels[..4], &[255, 255, 255, 255]);
    }

    #[test]
    fn bt709_red_converts_to_red() {
        let red = flat(63, 102, 240, Matrix::Bt709, false).to_rgba(2, 2);
        let [r, g, b, a] = red.pixels[..4] else {
            unreachable!()
        };
        assert!(
            r > 250 && g < 6 && b < 6 && a == 255,
            "{:?}",
            &red.pixels[..4]
        );
        assert_eq!(red.width, 2);
    }

    #[test]
    fn high_bit_depth_matches_eight_bit() {
        let mut picture = flat(0, 0, 0, Matrix::Bt601, true);
        picture.bit_depth = 10;
        picture.planes = [
            Plane::U16(vec![1023; 16]),
            Plane::U16(vec![512; 4]),
            Plane::U16(vec![512; 4]),
        ];
        let frame = picture.to_rgba(4, 4);
        assert_eq!(&frame.pixels[..4], &[255, 255, 255, 255]);
    }

    #[test]
    fn downscaling_averages_instead_of_dropping() {
        let mut picture = flat(0, 128, 128, Matrix::Bt601, true);
        picture.planes[0] = Plane::U8(
            (0..16)
                .map(|i| if (i % 4 + i / 4) % 2 == 0 { 0 } else { 255 })
                .collect(),
        );
        let frame = picture.to_rgba(1, 1);
        assert!((100..=155).contains(&frame.pixels[0]), "{:?}", frame.pixels);
    }
}
