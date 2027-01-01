use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Complex {
    re: f32,
    im: f32,
}

impl Complex {
    fn mul(self, other: Self) -> Self {
        Self {
            re: self.re * other.re - self.im * other.im,
            im: self.re * other.im + self.im * other.re,
        }
    }
}

fn fft(data: &mut [Complex], inverse: bool) {
    let n = data.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            data.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut length = 2;
    while length <= n {
        let angle = sign * 2.0 * PI / length as f32;
        let step = Complex {
            re: angle.cos(),
            im: angle.sin(),
        };
        for start in (0..n).step_by(length) {
            let mut twiddle = Complex { re: 1.0, im: 0.0 };
            for k in 0..length / 2 {
                let even = data[start + k];
                let odd = data[start + k + length / 2].mul(twiddle);
                data[start + k] = Complex {
                    re: even.re + odd.re,
                    im: even.im + odd.im,
                };
                data[start + k + length / 2] = Complex {
                    re: even.re - odd.re,
                    im: even.im - odd.im,
                };
                twiddle = twiddle.mul(step);
            }
        }
        length <<= 1;
    }
    if inverse {
        let scale = 1.0 / n as f32;
        for value in data {
            value.re *= scale;
            value.im *= scale;
        }
    }
}

fn fft_2d(field: &mut [Complex], size: usize, inverse: bool) {
    for row in field.chunks_mut(size) {
        fft(row, inverse);
    }
    let mut column = vec![Complex::default(); size];
    for x in 0..size {
        for y in 0..size {
            column[y] = field[y * size + x];
        }
        fft(&mut column, inverse);
        for y in 0..size {
            field[y * size + x] = column[y];
        }
    }
}

pub fn derive_height(normals: &[[f32; 2]], size: usize) -> Vec<f32> {
    assert!(size.is_power_of_two(), "a layer is a power of two");
    assert_eq!(normals.len(), size * size, "one normal per texel");

    let mut p = vec![Complex::default(); size * size];
    let mut q = vec![Complex::default(); size * size];
    for (index, normal) in normals.iter().enumerate() {
        let (x, y) = (normal[0], normal[1]);
        let z = (1.0 - x * x - y * y).max(0.0).sqrt().max(0.2);
        p[index].re = (-x / z).clamp(-5.0, 5.0);
        q[index].re = (y / z).clamp(-5.0, 5.0);
    }
    fft_2d(&mut p, size, false);
    fft_2d(&mut q, size, false);

    let cutoff = 2.0 * PI * 3.0 / size as f32;
    let frequency = |k: usize| {
        let signed = if k <= size / 2 {
            k as f32
        } else {
            k as f32 - size as f32
        };
        2.0 * PI * signed / size as f32
    };
    let mut height = vec![Complex::default(); size * size];
    for v in 0..size {
        let wv = frequency(v);
        for u in 0..size {
            let wu = frequency(u);
            let denominator = wu * wu + wv * wv;
            if denominator <= 0.0 {
                continue;
            }
            let index = v * size + u;
            let pass = 1.0 - (-denominator / (cutoff * cutoff)).exp();
            let sum = Complex {
                re: wu * p[index].re + wv * q[index].re,
                im: wu * p[index].im + wv * q[index].im,
            };
            height[index] = Complex {
                re: sum.im / denominator * pass,
                im: -sum.re / denominator * pass,
            };
        }
    }
    fft_2d(&mut height, size, true);

    let values: Vec<f32> = height.iter().map(|value| value.re).collect();
    let mut sorted = values.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let low = sorted[(sorted.len() as f32 * 0.005) as usize];
    let high = sorted[((sorted.len() as f32 * 0.995) as usize).min(sorted.len() - 1)];
    let range = (high - low).max(1e-6);
    values
        .iter()
        .map(|value| ((value - low) / range).clamp(0.0, 1.0))
        .collect()
}

pub fn halve(height: &[f32], size: usize) -> Vec<f32> {
    let half = (size / 2).max(1);
    let mut out = Vec::with_capacity(half * half);
    for y in 0..half {
        for x in 0..half {
            let at = |dx: usize, dy: usize| {
                height[((y * 2 + dy).min(size - 1)) * size + (x * 2 + dx).min(size - 1)]
            };
            out.push((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) * 0.25);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_derived_from_normals_matches_relief() {
        let size = 64usize;
        let relief = |u: f32, v: f32| {
            let t = 2.0 * PI / size as f32;
            (u * t * 5.0).sin() * (v * t * 6.0).cos() + 0.5 * (u * t * 7.0 + 1.0).cos()
        };
        let mut normals = Vec::with_capacity(size * size);
        let mut original = Vec::with_capacity(size * size);
        for v in 0..size {
            for u in 0..size {
                let (uf, vf) = (u as f32, v as f32);
                let du = (relief(uf + 0.5, vf) - relief(uf - 0.5, vf)) * 4.0;
                let dv = (relief(uf, vf + 0.5) - relief(uf, vf - 0.5)) * 4.0;
                let n = [-du, -dv, 1.0];
                let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                normals.push([n[0] / length, -n[1] / length]);
                original.push(relief(uf, vf));
            }
        }
        let height = derive_height(&normals, size);
        let mean = |values: &[f32]| values.iter().sum::<f32>() / values.len() as f32;
        let (ma, mb) = (mean(&original), mean(&height));
        let (mut covariance, mut va, mut vb) = (0.0, 0.0, 0.0);
        for (a, b) in original.iter().zip(&height) {
            covariance += (a - ma) * (b - mb);
            va += (a - ma) * (a - ma);
            vb += (b - mb) * (b - mb);
        }
        let correlation = covariance / (va.sqrt() * vb.sqrt());
        assert!(
            correlation > 0.99,
            "the relief came back with correlation {correlation}"
        );
    }

    #[test]
    fn flat_normal_map_produces_flat_height() {
        let size = 16usize;
        let height = derive_height(&vec![[0.0, 0.0]; size * size], size);
        let first = height[0];
        assert!(height.iter().all(|value| (value - first).abs() < 1e-4));
    }

    #[test]
    fn fft_inverse_round_trips() {
        let mut data: Vec<Complex> = (0..32)
            .map(|i| Complex {
                re: (i as f32 * 0.37).sin(),
                im: 0.0,
            })
            .collect();
        let original = data.clone();
        fft(&mut data, false);
        fft(&mut data, true);
        for (a, b) in data.iter().zip(&original) {
            assert!((a.re - b.re).abs() < 1e-4 && a.im.abs() < 1e-4);
        }
    }
}
