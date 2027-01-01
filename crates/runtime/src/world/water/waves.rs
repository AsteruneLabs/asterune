use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};

use asterune_game_protocol::WaterLook;
use glam::{IVec2, Vec2, Vec3};

pub const OCEAN_SIZE: u32 = 256;
pub const OCEAN_CASCADES: usize = 3;
pub const PATCH_SIZES: [f32; OCEAN_CASCADES] = [107.52, 18.84, 3.33];
const BAND_SPLIT_WAVES: f32 = 8.0;

const GRAVITY: f32 = 9.81;
const REFERENCE_WAVE_SPEED: f32 = 2.8;
pub const LOOP_SECONDS: f32 = 512.0;
pub const PM_BETA: f32 = 1.25;
pub const CAPILLARY_LENGTH: f32 = 0.007;

const SWELL_WAVELENGTH: f32 = 44.98;
const SWELL_SIGMA: f32 = 1.55;
const CHOP_WAVELENGTH: f32 = 1.54;
const CHOP_SIGMA: f32 = 0.007;
const CHOP_SIGMA_PER_SIZE: f32 = 0.07;
pub const CHOPPINESS: f32 = -1.0;
const FOLD_LIMIT: f32 = 0.64;
const WIND_TURN_SECONDS: f32 = 3.0;
const DEFAULT_WIND: Vec2 = Vec2::new(0.8, 0.6);

pub fn spreading_exponents(spread: f32) -> (f32, f32) {
    let spread = spread.clamp(0.0, 1.0);
    (1.0 + 23.0 * spread * spread, 1.0 + 3.0 * spread)
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Spectrum {
    pub swell_peak: f32,
    pub swell_scale: f32,
    pub chop_peak: f32,
    pub chop_scale: f32,
    pub height_sigma: f32,
    pub chop_sigma: f32,
}

fn pm_scale(peak: f32, sigma: f32) -> f32 {
    sigma * sigma * 4.0 * PM_BETA.sqrt() * peak * peak / std::f32::consts::PI.sqrt()
}

pub fn wave_gravity(look: &WaterLook) -> f32 {
    let speed = look.wave_speed.max(0.0) / REFERENCE_WAVE_SPEED;
    GRAVITY * speed * speed
}

pub fn swell_seconds(look: &WaterLook) -> f32 {
    let peak = spectrum(look.wave_size, look).swell_peak;
    TAU / (wave_gravity(look).max(1.0e-12) * peak).sqrt()
}

pub fn spectrum(wave_size: f32, look: &WaterLook) -> Spectrum {
    let size = wave_size.max(0.0);
    let swell_wavelength = if look.wave_length > 0.0 {
        look.wave_length.clamp(0.5, 500.0)
    } else {
        SWELL_WAVELENGTH * size.max(0.0028).sqrt()
    };
    let swell_peak = TAU / swell_wavelength;
    let height_sigma = SWELL_SIGMA * size;
    let chop_peak = TAU / CHOP_WAVELENGTH;
    let chop_sigma = (CHOP_SIGMA + CHOP_SIGMA_PER_SIZE * size.min(0.28)) * look.ripples.max(0.0);
    Spectrum {
        swell_peak,
        swell_scale: pm_scale(swell_peak, height_sigma),
        chop_peak,
        chop_scale: pm_scale(chop_peak, chop_sigma),
        height_sigma,
        chop_sigma,
    }
}

pub fn spreading_normalization(exponent: f32) -> f32 {
    const STEPS: usize = 720;
    let step = TAU / STEPS as f32;
    let total: f32 = (0..STEPS)
        .map(|i| {
            let theta = -std::f32::consts::PI + (i as f32 + 0.5) * step;
            (0.5 + 0.5 * theta.cos()).powf(exponent) * step
        })
        .sum();
    1.0 / total
}

pub fn cascade_bands() -> [[f32; 2]; OCEAN_CASCADES] {
    let mut bands = [[0.0; 2]; OCEAN_CASCADES];
    for (cascade, band) in bands.iter_mut().enumerate() {
        band[0] = if cascade == 0 {
            0.0
        } else {
            TAU / PATCH_SIZES[cascade] * BAND_SPLIT_WAVES
        };
        band[1] = match PATCH_SIZES.get(cascade + 1) {
            Some(next) => TAU / next * BAND_SPLIT_WAVES,
            None => TAU / PATCH_SIZES[cascade] * (OCEAN_SIZE / 2 - 1) as f32,
        };
    }
    bands
}

pub fn band_slope_variance(spectrum: &Spectrum, low: f32, high: f32) -> f32 {
    const STEPS: usize = 96;
    let low = low.max(1.0e-3);
    if high <= low {
        return 0.0;
    }
    let (ln_low, ln_high) = (low.ln(), high.ln());
    let step = (ln_high - ln_low) / STEPS as f32;
    (0..STEPS)
        .map(|i| {
            let k = (ln_low + (i as f32 + 0.5) * step).exp();
            let shape = |peak: f32| (-PM_BETA * (peak / k).powi(4)).exp();
            let damping = (-(k * CAPILLARY_LENGTH).powi(2)).exp();
            (spectrum.swell_scale * shape(spectrum.swell_peak)
                + spectrum.chop_scale * shape(spectrum.chop_peak))
                * damping
                * step
        })
        .sum()
}

pub fn band_variances(shape: &Spectrum) -> [f32; OCEAN_CASCADES] {
    let bands = cascade_bands();
    std::array::from_fn(|cascade| {
        let [low, high] = bands[cascade];
        let low_resolved = low.max(TAU / PATCH_SIZES[cascade]);
        band_slope_variance(shape, low_resolved, high)
    })
}

pub fn choppiness(requested: f32, slope_variance: f32) -> f32 {
    let wanted = requested.clamp(0.0, 2.0);
    let limit = FOLD_LIMIT / slope_variance.max(1.0e-6).sqrt();
    CHOPPINESS * wanted.min(limit)
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WavesOf {
    pub look: WaterLook,
    pub shape: Spectrum,
    pub variances: [f32; OCEAN_CASCADES],
}

impl WavesOf {
    pub fn new(look: WaterLook) -> Self {
        let shape = spectrum(look.wave_size, &look);
        Self {
            look,
            shape,
            variances: band_variances(&shape),
        }
    }

    pub fn height_sigma(&self) -> f32 {
        self.shape.height_sigma.hypot(self.shape.chop_sigma)
    }

    pub fn choppiness(&self) -> f32 {
        choppiness(self.look.choppiness, self.variances.iter().sum())
    }

    pub fn scales(&self, made: &WavesOf) -> [f32; 4] {
        let mut scales = [0.0; 4];
        scales[3] = self.choppiness() / made.choppiness().min(-1.0e-3);
        for (cascade, scale) in scales.iter_mut().take(OCEAN_CASCADES).enumerate() {
            let made = made.variances[cascade].max(1.0e-9);
            *scale = (self.variances[cascade] / made).sqrt().min(4.0);
        }
        scales
    }

    pub fn turn(&self, made: &WaterLook, wind: Vec2) -> Vec2 {
        let own = self.look.wave_direction;
        if own == made.wave_direction {
            return Vec2::X;
        }
        let own = Vec2::new(own[0], own[2]).try_normalize().unwrap_or(wind);
        Vec2::new(wind.dot(own), wind.perp_dot(own))
    }
}

/// How much of the waves there is over `depth` metres of water: they feel the
/// bottom. Must match `waves_over` in `shaders/water.wgsl`.
fn waves_over(depth: f32, height_sigma: f32) -> f32 {
    let t = (depth / (height_sigma * 7.0).max(0.35)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Debug)]
pub struct Sea {
    pub made: WavesOf,
    pub wind: Vec2,
    pub seconds: f64,
    bins: Option<Arc<Bins>>,
    moment: Option<Arc<Moment>>,
    before: Option<Arc<Moment>>,
    known: Vec<WavesOf>,
}

impl Default for Sea {
    fn default() -> Self {
        Self {
            made: WavesOf::new(WaterLook::default()),
            wind: DEFAULT_WIND,
            seconds: 0.0,
            bins: None,
            moment: None,
            before: None,
            known: Vec::new(),
        }
    }
}

impl Sea {
    pub fn advance(
        &mut self,
        now: f64,
        dt: f32,
        looks: impl Iterator<Item = WaterLook>,
        global_wind: Vec3,
    ) {
        if self.seconds != now {
            self.seconds = now;
            self.before = self.moment.take();
        }
        let sigma = |look: &WaterLook| {
            let shape = spectrum(look.wave_size, look);
            shape.height_sigma.hypot(shape.chop_sigma)
        };
        let made = looks
            .map(|look| (sigma(&look), look))
            .reduce(|a, b| if b.0 > a.0 { b } else { a })
            .map_or_else(WaterLook::default, |(_, look)| look);
        if made != self.made.look {
            self.made = WavesOf::new(made);
        }
        let flat = |v: Vec3| Vec2::new(v.x, v.z).try_normalize();
        let target = flat(Vec3::from_array(made.wave_direction))
            .or_else(|| flat(global_wind))
            .unwrap_or(DEFAULT_WIND);
        if self.wind.distance_squared(target) > 1.0e-8 {
            let blend = 1.0 - (-dt / WIND_TURN_SECONDS).exp();
            let turned = self.wind.lerp(target, blend).try_normalize();
            self.wind = turned.unwrap_or(target);
        } else {
            self.wind = target;
        }
    }

    fn of(&mut self, look: &WaterLook) -> WavesOf {
        const KEPT: usize = 32;
        if let Some(known) = self.known.iter().find(|known| known.look == *look) {
            return *known;
        }
        if self.known.len() == KEPT {
            self.known.clear();
        }
        let made = WavesOf::new(*look);
        self.known.push(made);
        made
    }

    pub fn on(&mut self, look: &WaterLook) -> Option<Waves> {
        const LEAST: f32 = 0.02;
        const LONGEST_STEP: f32 = 0.25;
        let own = self.of(look);
        if own.height_sigma() < LEAST {
            return None;
        }
        let same = |bins: &&Arc<Bins>| bins.wind == self.wind && bins.made == self.made;
        let bins = match self.bins.as_ref().filter(same) {
            Some(bins) => Arc::clone(bins),
            None => {
                self.moment = None;
                Arc::clone(self.bins.insert(Arc::new(Bins {
                    made: self.made,
                    wind: self.wind,
                    all: OnceLock::new(),
                })))
            }
        };
        let seconds = self.seconds;
        let moment = self.moment.get_or_insert_with(|| {
            Arc::new(Moment {
                bins,
                seconds,
                grid: OnceLock::new(),
            })
        });
        let [height, .., pinch] = own.scales(&self.made);
        let before = self.before.as_ref().and_then(|before| {
            let passed = (seconds - before.seconds) as f32;
            (passed > 0.0 && passed < LONGEST_STEP).then(|| (Arc::clone(before), passed))
        });
        Some(Waves {
            moment: Arc::clone(moment),
            before,
            height,
            pinch,
            turn: own.turn(&self.made.look, self.wind),
            height_sigma: own.height_sigma(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Waves {
    moment: Arc<Moment>,
    before: Option<(Arc<Moment>, f32)>,
    height: f32,
    pinch: f32,
    turn: Vec2,
    height_sigma: f32,
}

impl Waves {
    pub fn reach(&self) -> f32 {
        self.height_sigma * 4.0
    }

    pub fn lift(&self, at: Vec2, depth: f32) -> f32 {
        self.lift_at(&self.moment, at, depth)
    }

    pub fn rise(&self, at: Vec2, depth: f32) -> f32 {
        self.before.as_ref().map_or(0.0, |(before, passed)| {
            (self.lift(at, depth) - self.lift_at(before, at, depth)) / passed
        })
    }

    fn lift_at(&self, moment: &Moment, at: Vec2, depth: f32) -> f32 {
        let fade = waves_over(depth, self.height_sigma) * self.height;
        if fade <= 0.0 {
            return 0.0;
        }
        let turn = self.turn;
        let to_waves = |v: Vec2| Vec2::new(turn.dot(v), turn.perp_dot(v));
        let from_waves = |v: Vec2| cmul(turn, v);
        let grid = moment.grid();
        let mut rest = at;
        for _ in 0..3 {
            let [_, x, z] = grid.at(to_waves(rest));
            rest = at - from_waves(Vec2::new(x, z)) * self.pinch * fade;
        }
        grid.at(to_waves(rest))[0] * fade
    }

    pub fn lift_in(&self, at: Vec2, local: Vec2, half: Vec2) -> f32 {
        match share_in(local, half) {
            0.0 => 0.0,
            share => self.lift(at, f32::INFINITY) * share,
        }
    }

    pub fn rise_in(&self, at: Vec2, local: Vec2, half: Vec2) -> f32 {
        match share_in(local, half) {
            0.0 => 0.0,
            share => self.rise(at, f32::INFINITY) * share,
        }
    }
}

/// Must match `vs_main` in `shaders/water.wgsl`.
fn share_in(local: Vec2, half: Vec2) -> f32 {
    const SIDE: f32 = 0.07;
    let inside = (0.5 - local.abs() * 0.5 / half.max(Vec2::splat(1.0e-3))).min_element();
    let t = (inside / SIDE).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn cmul(a: Vec2, b: Vec2) -> Vec2 {
    Vec2::new(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x)
}

fn hash(value: u32) -> u32 {
    let h = value.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let h = ((h >> ((h >> 28) + 4)) ^ h).wrapping_mul(277_803_737);
    (h >> 22) ^ h
}

fn gaussian_pair(bin: IVec2) -> Vec2 {
    let seed = hash(bin.x as u32 ^ hash(bin.y as u32 ^ hash(0x51_ed27)));
    let (a, b) = (hash(seed), hash(seed ^ 0x9e37_79b9));
    let u1 = ((a >> 8) as f32 / 16_777_216.0).max(1.0e-7);
    let u2 = (b >> 8) as f32 / 16_777_216.0;
    Vec2::from_angle(TAU * u2) * (-2.0 * u1.ln()).sqrt()
}

#[derive(Clone, Copy, Debug)]
struct Bin {
    at: IVec2,
    still: Vec2,
    against: Vec2,
    frequency: f32,
}

#[derive(Debug)]
struct Bins {
    made: WavesOf,
    wind: Vec2,
    all: OnceLock<Vec<Bin>>,
}

impl Bins {
    fn all(&self) -> &[Bin] {
        self.all.get_or_init(|| self.gather())
    }

    fn gather(&self) -> Vec<Bin> {
        let look = &self.made.look;
        let step = TAU / PATCH_SIZES[0];
        let [_, high] = cascade_bands()[0];
        let (swell, chop) = spreading_exponents(look.wave_spread);
        let normal = [swell, chop].map(spreading_normalization);
        let amplitude = |k: Vec2| {
            let length = k.length();
            if length >= high {
                return 0.0;
            }
            let lobe = (0.5 + 0.5 * (k / length).dot(self.wind)).max(1.0e-6);
            let band = |peak: f32, scale: f32| {
                scale * (-PM_BETA * (peak / length).powi(4)).exp() / length.powi(4)
            };
            let shape = &self.made.shape;
            let energy = band(shape.swell_peak, shape.swell_scale) * normal[0] * lobe.powf(swell)
                + band(shape.chop_peak, shape.chop_scale) * normal[1] * lobe.powf(chop);
            let damping = (-(length * CAPILLARY_LENGTH).powi(2)).exp();
            (energy * damping * 0.25).max(0.0).sqrt() * step
        };
        let gravity = wave_gravity(look);
        let slowest = TAU / LOOP_SECONDS;
        let most = (high / step).ceil() as i32;
        let mut bins = Vec::new();
        for y in -most..=most {
            for x in 0..=most {
                if x == 0 && y <= 0 {
                    continue;
                }
                let at = IVec2::new(x, y);
                let k = at.as_vec2() * step;
                let bin = Bin {
                    at,
                    still: gaussian_pair(at) * amplitude(k),
                    against: gaussian_pair(-at) * amplitude(-k),
                    frequency: ((gravity * k.length()).sqrt() / slowest).floor() * slowest,
                };
                if bin.still != Vec2::ZERO || bin.against != Vec2::ZERO {
                    bins.push(bin);
                }
            }
        }
        bins
    }
}

#[derive(Debug)]
struct Moment {
    bins: Arc<Bins>,
    seconds: f64,
    grid: OnceLock<Grid>,
}

impl Moment {
    fn grid(&self) -> &Grid {
        self.grid
            .get_or_init(|| Grid::new(self.bins.all(), &self.bins.made, self.seconds))
    }
}

const GRID: usize = 128;

struct Grid(Vec<[f32; 3]>);

impl std::fmt::Debug for Grid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Grid({GRID})")
    }
}

impl Grid {
    fn new(bins: &[Bin], made: &WavesOf, seconds: f64) -> Self {
        let seconds = seconds.rem_euclid(f64::from(LOOP_SECONDS)) as f32;
        let choppiness = made.choppiness();
        let (mut first, mut second) = (Field::new(), Field::new());
        for bin in bins {
            let turn = Vec2::from_angle(-bin.frequency * seconds);
            let mirrored = Vec2::new(bin.against.x, -bin.against.y);
            let wave = cmul(bin.still, turn) + cmul(mirrored, Vec2::new(turn.x, -turn.y));
            let along = bin.at.as_vec2().normalize() * choppiness;
            for (at, wave, along) in [
                (bin.at, wave, along),
                (-bin.at, Vec2::new(wave.x, -wave.y), -along),
            ] {
                first.set(at, wave * (1.0 + along.x));
                second.set(at, Vec2::new(wave.y, -wave.x) * along.y);
            }
        }
        first.transform();
        second.transform();
        Self(
            (0..GRID * GRID)
                .map(|index| {
                    [
                        first.real[index],
                        first.imaginary[index],
                        second.real[index],
                    ]
                })
                .collect(),
        )
    }

    fn at(&self, at: Vec2) -> [f32; 3] {
        let at = at - PATCH_SIZES[0] / OCEAN_SIZE as f32 * 0.5;
        let at = at * (GRID as f32 / PATCH_SIZES[0]);
        let low = at.floor();
        let t = at - low;
        let low = low.as_ivec2();
        let of = |x: i32, z: i32| {
            let wrap = |i: i32| i.rem_euclid(GRID as i32) as usize;
            self.0[wrap(low.y + z) * GRID + wrap(low.x + x)]
        };
        let (a, b, c, d) = (of(0, 0), of(1, 0), of(0, 1), of(1, 1));
        std::array::from_fn(|field| {
            let near = a[field] + (b[field] - a[field]) * t.x;
            let far = c[field] + (d[field] - c[field]) * t.x;
            near + (far - near) * t.y
        })
    }
}

struct Field {
    real: Vec<f32>,
    imaginary: Vec<f32>,
}

impl Field {
    fn new() -> Self {
        Self {
            real: vec![0.0; GRID * GRID],
            imaginary: vec![0.0; GRID * GRID],
        }
    }

    fn set(&mut self, at: IVec2, value: Vec2) {
        let wrap = |i: i32| i.rem_euclid(GRID as i32) as usize;
        let index = wrap(at.y) * GRID + wrap(at.x);
        self.real[index] = value.x;
        self.imaginary[index] = value.y;
    }

    fn transform(&mut self) {
        for _ in 0..2 {
            self.transform_columns();
            self.transpose();
        }
    }

    fn transpose(&mut self) {
        for values in [&mut self.real, &mut self.imaginary] {
            for row in 0..GRID {
                for column in 0..row {
                    values.swap(row * GRID + column, column * GRID + row);
                }
            }
        }
    }

    fn transform_columns(&mut self) {
        const BITS: u32 = GRID.ilog2();
        for row in 0..GRID {
            let other = row.reverse_bits() >> (usize::BITS - BITS);
            if other > row {
                for values in [&mut self.real, &mut self.imaginary] {
                    let (low, high) = values.split_at_mut(other * GRID);
                    low[row * GRID..][..GRID].swap_with_slice(&mut high[..GRID]);
                }
            }
        }
        let mut half = 1;
        while half < GRID {
            let turn = std::f32::consts::PI / half as f32;
            for offset in 0..half {
                let (sine, cosine) = (turn * offset as f32).sin_cos();
                for start in (offset..GRID).step_by(half * 2) {
                    self.butterfly(start, start + half, cosine, sine);
                }
            }
            half *= 2;
        }
    }

    fn butterfly(&mut self, near: usize, far: usize, cosine: f32, sine: f32) {
        fn rows(values: &mut [f32], near: usize, far: usize) -> [&mut [f32; GRID]; 2] {
            let (low, high) = values.split_at_mut(far * GRID);
            let near = (&mut low[near * GRID..][..GRID]).try_into();
            let far = (&mut high[..GRID]).try_into();
            [near.expect("a row"), far.expect("a row")]
        }
        let [near_real, far_real] = rows(&mut self.real, near, far);
        let [near_imaginary, far_imaginary] = rows(&mut self.imaginary, near, far);
        for column in 0..GRID {
            let (x, y) = (far_real[column], far_imaginary[column]);
            let (x, y) = (x * cosine - y * sine, x * sine + y * cosine);
            far_real[column] = near_real[column] - x;
            far_imaginary[column] = near_imaginary[column] - y;
            near_real[column] += x;
            near_imaginary[column] += y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rough() -> WaterLook {
        WaterLook {
            wave_size: 0.22,
            ..WaterLook::default()
        }
    }

    fn sea_of(looks: &[WaterLook], seconds: f64) -> Sea {
        let mut sea = Sea::default();
        sea.advance(seconds, f32::INFINITY, looks.iter().copied(), Vec3::ZERO);
        sea
    }

    fn places() -> impl Iterator<Item = Vec2> {
        let step = PATCH_SIZES[0] / 30.0;
        (0..900).map(move |index| Vec2::new((index % 30) as f32, (index / 30) as f32) * step)
    }

    #[test]
    fn wave_size_controls_height_distribution() {
        let look = rough();
        let waves = sea_of(&[look], 40.0).on(&look).unwrap();
        let heights: Vec<f32> = places().map(|at| waves.lift(at, 50.0)).collect();
        let mean = heights.iter().sum::<f32>() / heights.len() as f32;
        let sigma =
            (heights.iter().map(|h| (h - mean).powi(2)).sum::<f32>() / heights.len() as f32).sqrt();
        assert!(mean.abs() < 0.08, "{mean}");
        assert!((0.25..0.40).contains(&sigma), "{sigma}");
        assert!(heights.iter().all(|height| height.abs() < waves.reach()));
    }

    #[test]
    fn crests_run_with_wind() {
        let look = WaterLook {
            wave_direction: [1.0, 0.0, 0.0],
            wave_spread: 1.0,
            ..rough()
        };
        let waves = |seconds: f64| sea_of(&[look], seconds).on(&look).unwrap();
        let (now, later) = (waves(10.0), waves(10.3));
        let differs = |shift: f32| -> f32 {
            places()
                .map(|at| (now.lift(at, 50.0) - later.lift(at + Vec2::X * shift, 50.0)).powi(2))
                .sum()
        };
        assert!(differs(1.2) < differs(0.0) * 0.5);
        assert!(differs(-1.2) > differs(0.0) * 1.5);
    }

    #[test]
    fn calmer_water_reduces_wave_amplitude() {
        let (rough, calm) = (
            rough(),
            WaterLook {
                wave_size: 0.05,
                wave_length: 21.0,
                ..WaterLook::default()
            },
        );
        let mut sea = sea_of(&[calm, rough], 7.0);
        assert_eq!(sea.made.look, rough);
        let (high, low) = (sea.on(&rough).unwrap(), sea.on(&calm).unwrap());
        let most = |waves: &Waves| {
            places()
                .map(|at| waves.lift(at, 50.0).abs())
                .fold(0.0, f32::max)
        };
        assert!(most(&low) > 0.05 && most(&low) < most(&high) * 0.5);
    }

    #[test]
    fn water_body_rotates_wave_direction() {
        let calm = WaterLook {
            wave_size: 0.2,
            ..rough()
        };
        let turned = WaterLook {
            wave_direction: [-DEFAULT_WIND.y, 0.0, DEFAULT_WIND.x],
            ..calm
        };
        let mut sea = sea_of(&[rough(), calm, turned], 7.0);
        let (along, across) = (sea.on(&calm).unwrap(), sea.on(&turned).unwrap());
        for at in places().step_by(7) {
            let there = Vec2::new(-at.y, at.x);
            let (one, other) = (along.lift(at, 50.0), across.lift(there, 50.0));
            assert!((one - other).abs() < 1e-3, "{at}: {one} {other}");
        }
    }

    #[test]
    fn sea_direction_adapts_gradually_to_wind() {
        let mut sea = sea_of(&[rough()], 0.0);
        let before = sea.wind;
        sea.advance(0.1, 0.1, std::iter::once(rough()), Vec3::NEG_X * 5.0);
        assert!(sea.wind != before && sea.wind.dot(Vec2::NEG_X) < 0.0);
        for _ in 0..300 {
            sea.advance(0.1, 0.1, std::iter::once(rough()), Vec3::NEG_X * 5.0);
        }
        assert!(sea.wind.dot(Vec2::NEG_X) > 0.999);
    }

    #[test]
    fn transform_sums_input_waves() {
        let mut field = Field::new();
        let waves = [
            (IVec2::new(3, -5), Vec2::new(0.7, -0.2)),
            (IVec2::new(-46, 12), Vec2::new(-0.1, 0.4)),
        ];
        for (at, value) in waves {
            field.set(at, value);
        }
        field.transform();
        for (x, z) in [(0, 0), (1, 0), (0, 1), (37, 90), (127, 64)] {
            let expected: Vec2 = waves
                .iter()
                .map(|(at, value)| {
                    let turns = (at.x * x + at.y * z) as f32 / GRID as f32;
                    cmul(*value, Vec2::from_angle(turns * TAU))
                })
                .sum();
            let index = z as usize * GRID + x as usize;
            let found = Vec2::new(field.real[index], field.imaginary[index]);
            assert!(found.distance(expected) < 1e-4, "{x} {z}: {found}");
        }
    }

    #[test]
    fn rise_matches_surface_vertical_velocity() {
        let look = rough();
        let at = Vec2::new(13.0, -7.0);
        let height = |seconds| {
            let waves = sea_of(&[look], seconds).on(&look).unwrap();
            waves.lift(at, 50.0)
        };
        let mut sea = sea_of(&[look], 4.0);
        let still = sea.on(&look).unwrap();
        assert_eq!(still.rise(at, 50.0), 0.0);
        sea.advance(4.02, 0.02, std::iter::once(look), Vec3::ZERO);
        let rise = sea.on(&look).unwrap().rise(at, 50.0);
        let climbed = (height(4.06) - height(3.96)) / 0.1;
        assert!(rise.abs() > 0.02, "{rise}");
        assert!(
            (rise - climbed).abs() < rise.abs() * 0.2,
            "{rise} {climbed}"
        );
    }

    #[test]
    fn waves_flatten_over_shallow_ground() {
        let look = rough();
        let waves = sea_of(&[look], 3.0).on(&look).unwrap();
        let at = places()
            .max_by(|a, b| waves.lift(*a, 50.0).total_cmp(&waves.lift(*b, 50.0)))
            .unwrap();
        assert_eq!(waves.lift(at, 0.0), 0.0);
        assert!(waves.lift(at, 0.6) < waves.lift(at, 50.0) * 0.5);
    }

    #[test]
    fn sea_repeats_after_loop_period() {
        let look = rough();
        let waves = |seconds: f64| sea_of(&[look], seconds).on(&look).unwrap();
        let (now, again) = (waves(3.5), waves(3.5 + f64::from(LOOP_SECONDS)));
        for at in places().step_by(50) {
            assert!((now.lift(at, 50.0) - again.lift(at, 50.0)).abs() < 1e-3);
        }
    }

    #[test]
    fn spreading_integrates_to_one() {
        let (swell, chop) = spreading_exponents(0.5);
        for exponent in [1.0, chop, swell, 12.0, spreading_exponents(1.0).0] {
            let n = spreading_normalization(exponent);
            let total: f32 = (0..3600)
                .map(|i| {
                    let step = std::f32::consts::TAU / 3600.0;
                    let theta = -std::f32::consts::PI + (i as f32 + 0.5) * step;
                    n * (0.5 + 0.5 * theta.cos()).powf(exponent) * step
                })
                .sum();
            assert!((total - 1.0).abs() < 1.0e-3, "{exponent}: {total}");
        }
    }

    #[test]
    fn bands_tile_spectrum_without_overlap() {
        let bands = cascade_bands();
        for pair in bands.windows(2) {
            assert_eq!(pair[0][1], pair[1][0]);
        }
        for (cascade, band) in bands.iter().enumerate() {
            let nyquist = std::f32::consts::PI * OCEAN_SIZE as f32 / PATCH_SIZES[cascade];
            assert!(band[0] < band[1]);
            assert!(
                band[1] < nyquist,
                "cascade {cascade} reaches its Nyquist row"
            );
        }
    }

    #[test]
    fn swell_scale_matches_height() {
        let shape = spectrum(0.6, &WaterLook::default());
        let steps = 20_000;
        let (low, high) = (1.0e-3_f32, 50.0_f32);
        let step = (high.ln() - low.ln()) / steps as f32;
        let variance: f32 = (0..steps)
            .map(|i| {
                let k = (low.ln() + (i as f32 + 0.5) * step).exp();
                let psi = shape.swell_scale * (-PM_BETA * (shape.swell_peak / k).powi(4)).exp()
                    / (k * k * k);
                psi * k * step
            })
            .sum();
        let expected = shape.height_sigma * shape.height_sigma;
        assert!(
            (variance - expected).abs() < expected * 0.01,
            "{variance} vs {expected}"
        );
    }

    #[test]
    fn choppiness_is_limited_for_steep_seas() {
        let slope = |size: f32| -> f32 {
            let shape = spectrum(size, &WaterLook::default());
            cascade_bands()
                .iter()
                .map(|[low, high]| band_slope_variance(&shape, *low, *high))
                .sum()
        };
        assert_eq!(choppiness(1.0, slope(0.224)), CHOPPINESS);
        let storm = choppiness(2.0, slope(0.42));
        assert!(storm > CHOPPINESS * 2.0 && storm < CHOPPINESS);
        assert_eq!(choppiness(0.0, slope(0.28)), 0.0);
    }

    #[test]
    fn rougher_seas_are_steeper() {
        let bands = cascade_bands();
        let total = |size: f32| -> f32 {
            let shape = spectrum(size, &WaterLook::default());
            bands
                .iter()
                .map(|[low, high]| band_slope_variance(&shape, *low, *high))
                .sum()
        };
        assert!(total(0.0) > 0.0, "still water keeps its ripples");
        assert!(total(0.15) < total(0.5));
        assert!(total(0.5) < total(1.0));
        assert!(total(1.0) < 1.0);
    }
}
