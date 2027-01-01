pub(crate) const SIZE: u32 = 64;

pub(crate) static TILE: &[u8] = include_bytes!("blue_noise.bin");

#[cfg(test)]
mod tests {
    use super::{SIZE, TILE};

    const N: usize = SIZE as usize;
    const COUNT: usize = N * N;

    fn void_and_cluster(seed: u64) -> Vec<usize> {
        let sigma = 1.5f32;
        let mut kernel = vec![0.0f32; COUNT];
        for dy in 0..N {
            for dx in 0..N {
                let x = dx.min(N - dx) as f32;
                let y = dy.min(N - dy) as f32;
                kernel[dy * N + dx] = (-(x * x + y * y) / (2.0 * sigma * sigma)).exp();
            }
        }
        let splat = |energy: &mut [f32], at: usize, sign: f32| {
            let (ax, ay) = (at % N, at / N);
            for (index, value) in energy.iter_mut().enumerate() {
                let dx = (index % N + N - ax) % N;
                let dy = (index / N + N - ay) % N;
                *value += sign * kernel[dy * N + dx];
            }
        };
        let pick = |energy: &[f32], set: &[bool], want: bool, highest: bool| {
            (0..COUNT)
                .filter(|&i| set[i] == want)
                .max_by(|&a, &b| {
                    let order = energy[a].total_cmp(&energy[b]);
                    if highest { order } else { order.reverse() }
                })
                .expect("a candidate")
        };
        let mut state = seed | 1;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut ones = vec![false; COUNT];
        let mut energy = vec![0.0f32; COUNT];
        let initial = COUNT / 10;
        let mut placed = 0;
        while placed < initial {
            let at = (random() % COUNT as u64) as usize;
            if !ones[at] {
                ones[at] = true;
                splat(&mut energy, at, 1.0);
                placed += 1;
            }
        }
        loop {
            let cluster = pick(&energy, &ones, true, true);
            ones[cluster] = false;
            splat(&mut energy, cluster, -1.0);
            let void = pick(&energy, &ones, false, false);
            ones[void] = true;
            splat(&mut energy, void, 1.0);
            if void == cluster {
                break;
            }
        }
        let mut rank = vec![0usize; COUNT];
        {
            let (mut set, mut field) = (ones.clone(), energy.clone());
            for r in (0..initial).rev() {
                let cluster = pick(&field, &set, true, true);
                set[cluster] = false;
                splat(&mut field, cluster, -1.0);
                rank[cluster] = r;
            }
        }
        for r in initial..COUNT / 2 {
            let void = pick(&energy, &ones, false, false);
            ones[void] = true;
            splat(&mut energy, void, 1.0);
            rank[void] = r;
        }
        let mut zeros = vec![0.0f32; COUNT];
        for at in (0..COUNT).filter(|&i| !ones[i]) {
            splat(&mut zeros, at, 1.0);
        }
        for r in COUNT / 2..COUNT {
            let cluster = pick(&zeros, &ones, false, true);
            ones[cluster] = true;
            splat(&mut zeros, cluster, -1.0);
            rank[cluster] = r;
        }
        rank
    }

    #[test]
    #[ignore = "writes blue_noise.bin"]
    fn regenerate_blue_noise() {
        let red = void_and_cluster(0x9e37_79b9_7f4a_7c15);
        let green = void_and_cluster(0xc2b2_ae3d_27d4_eb4f);
        let bytes: Vec<u8> = red
            .iter()
            .zip(&green)
            .flat_map(|(r, g)| [(r * 256 / COUNT) as u8, (g * 256 / COUNT) as u8])
            .collect();
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/render/post/blue_noise.bin"
        );
        asterune_platform::fs::write(path, bytes).expect("write blue_noise.bin");
    }

    fn channel(index: usize) -> Vec<f32> {
        TILE.as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (f32::from(pair[index]) + 0.5) / 256.0)
            .collect()
    }

    #[test]
    fn blue_noise_channels_are_uniform() {
        assert_eq!(TILE.len(), COUNT * 2);
        for index in 0..2 {
            let mut histogram = [0usize; 256];
            for pair in TILE.as_chunks::<2>().0 {
                histogram[usize::from(pair[index])] += 1;
            }
            assert!(
                histogram.iter().all(|&count| count == COUNT / 256),
                "channel {index} is not a permutation of 16 copies of every value"
            );
        }
    }

    #[test]
    fn blue_noise_lacks_low_frequencies() {
        let white = 1.0 / 12.0 / 16.0;
        for index in 0..2 {
            let values = channel(index);
            let mut variance = 0.0;
            let blocks = (N / 4) * (N / 4);
            for by in 0..N / 4 {
                for bx in 0..N / 4 {
                    let mut mean = 0.0;
                    for y in 0..4 {
                        for x in 0..4 {
                            mean += values[(by * 4 + y) * N + bx * 4 + x] / 16.0;
                        }
                    }
                    variance += (mean - 0.5f32).powi(2) / blocks as f32;
                }
            }
            assert!(
                variance < white * 0.25,
                "channel {index}: block variance {variance:.5} against white noise's {white:.5}"
            );
        }
    }

    #[test]
    fn blue_noise_channels_are_independent() {
        let (red, green) = (channel(0), channel(1));
        let covariance: f32 = red
            .iter()
            .zip(&green)
            .map(|(r, g)| (r - 0.5) * (g - 0.5))
            .sum::<f32>()
            / COUNT as f32;
        let correlation = covariance * 12.0;
        assert!(
            correlation.abs() < 0.05,
            "channels correlate: {correlation:.3}"
        );
    }
}
