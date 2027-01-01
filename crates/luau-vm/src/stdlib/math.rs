use crate::VResult;
use crate::api::*;
use crate::state::State;

const PI: f64 = std::f64::consts::PI;
const RADIANS_PER_DEGREE: f64 = PI / 180.0;
pub(crate) const PCG32_INC: u64 = 105;
pub(crate) const PCG32_MULTIPLIER: u64 = 6364136223846793005;

pub fn pcg32_random(state: &mut u64) -> u32 {
    let oldstate = *state;
    *state = oldstate
        .wrapping_mul(PCG32_MULTIPLIER)
        .wrapping_add(PCG32_INC | 1);
    let xorshifted = (((oldstate >> 18) ^ oldstate) >> 27) as u32;
    let rot = (oldstate >> 59) as u32;
    xorshifted.rotate_right(rot)
}

pub fn pcg32_seed(state: &mut u64, seed: u64) {
    *state = 0;
    pcg32_random(state);
    *state = state.wrapping_add(seed);
    pcg32_random(state);
}

macro_rules! unary {
    ($name:ident, $f:expr) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let f: fn(f64) -> f64 = $f;
                pushnumber(l, f(checknumber(l, 1)?));
                Ok(1)
            }
        }
    };
}

macro_rules! binary {
    ($name:ident, $f:expr) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let f: fn(f64, f64) -> f64 = $f;
                let a = checknumber(l, 1)?;
                let b = checknumber(l, 2)?;
                pushnumber(l, f(a, b));
                Ok(1)
            }
        }
    };
}

unary!(abs, f64::abs);
unary!(sin, f64::sin);
unary!(sinh, f64::sinh);
unary!(cos, f64::cos);
unary!(cosh, f64::cosh);
unary!(tan, f64::tan);
unary!(tanh, f64::tanh);
unary!(asin, f64::asin);
unary!(acos, f64::acos);
unary!(atan, f64::atan);
binary!(atan2, f64::atan2);
unary!(ceil, f64::ceil);
unary!(floor, f64::floor);
binary!(fmod, |a, b| a % b);
unary!(sqrt, f64::sqrt);
binary!(pow, f64::powf);
unary!(log10, f64::log10);
unary!(exp, f64::exp);
unary!(deg, |x| x / RADIANS_PER_DEGREE);
unary!(rad, |x| x * RADIANS_PER_DEGREE);
unary!(sign, |v| if v > 0.0 {
    1.0
} else if v < 0.0 {
    -1.0
} else {
    0.0
});
unary!(round, f64::round);

unsafe fn modf(l: *mut State) -> VResult<i32> {
    unsafe {
        let (ip, fp) = split(checknumber(l, 1)?);
        pushnumber(l, ip);
        pushnumber(l, fp);
        Ok(2)
    }
}

unsafe fn log(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = checknumber(l, 1)?;
        let res = if type_(l, 2) <= 0 {
            x.ln()
        } else {
            let base = checknumber(l, 2)?;
            if base == 2.0 {
                x.log2()
            } else if base == 10.0 {
                x.log10()
            } else {
                x.ln() / base.ln()
            }
        };
        pushnumber(l, res);
        Ok(1)
    }
}

pub fn split(x: f64) -> (f64, f64) {
    let whole = x.trunc();
    let rest = if x.is_infinite() { 0.0 } else { x - whole };
    (whole, rest.copysign(x))
}

pub fn frexp(x: f64) -> (f64, i32) {
    if x == 0.0 || x.is_nan() || x.is_infinite() {
        return (x, 0);
    }
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 {
        let (m, e) = frexp(x * 2f64.powi(64));
        return (m, e - 64);
    }
    let e = exp - 1022;
    let m = f64::from_bits((bits & !(0x7ffu64 << 52)) | (1022u64 << 52));
    (m, e)
}

pub fn ldexp(x: f64, e: i32) -> f64 {
    let mut x = x;
    let mut e = e;
    while e > 1000 {
        x *= 2f64.powi(1000);
        e -= 1000;
    }
    while e < -1000 {
        x *= 2f64.powi(-1000);
        e += 1000;
    }
    x * 2f64.powi(e)
}

unsafe fn frexp_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        let (m, e) = frexp(checknumber(l, 1)?);
        pushnumber(l, m);
        pushinteger(l, e);
        Ok(2)
    }
}

unsafe fn ldexp_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = checknumber(l, 1)?;
        let e = checkinteger(l, 2)?;
        pushnumber(l, ldexp(x, e));
        Ok(1)
    }
}

unsafe fn min(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut dmin = checknumber(l, 1)?;
        for i in 2..=n {
            let d = checknumber(l, i)?;
            if d < dmin {
                dmin = d;
            }
        }
        pushnumber(l, dmin);
        Ok(1)
    }
}

unsafe fn max(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut dmax = checknumber(l, 1)?;
        for i in 2..=n {
            let d = checknumber(l, i)?;
            if d > dmax {
                dmax = d;
            }
        }
        pushnumber(l, dmax);
        Ok(1)
    }
}

pub(crate) unsafe fn random(l: *mut State) -> VResult<i32> {
    unsafe {
        let g = (*l).global;
        match gettop(l) {
            0 => {
                let rl = pcg32_random(&mut (*g).rngstate) as u64;
                let rh = pcg32_random(&mut (*g).rngstate) as u64;
                pushnumber(l, ldexp((rl | (rh << 32)) as f64, -64));
            }
            1 => {
                let u = checkinteger(l, 1)?;
                if u < 1 {
                    return Err(argerror(l, 1, "interval is empty"));
                }
                let x = (u as u64) * pcg32_random(&mut (*g).rngstate) as u64;
                pushinteger(l, (1 + (x >> 32)) as i32);
            }
            2 => {
                let lo = checkinteger(l, 1)?;
                let up = checkinteger(l, 2)?;
                if lo > up {
                    return Err(argerror(l, 2, "interval is empty"));
                }
                let ul = (up as u32).wrapping_sub(lo as u32);
                if ul == u32::MAX {
                    return Err(argerror(l, 2, "interval is too large"));
                }
                let x = (ul as u64 + 1) * pcg32_random(&mut (*g).rngstate) as u64;
                pushinteger(l, (lo as i64 + (x >> 32) as i64) as i32);
            }
            _ => return Err(error_msg(l, "wrong number of arguments")),
        }
        Ok(1)
    }
}

unsafe fn randomseed(l: *mut State) -> VResult<i32> {
    unsafe {
        let seed = checkinteger(l, 1)?;
        pcg32_seed(&mut (*(*l).global).rngstate, seed as i64 as u64);
        Ok(0)
    }
}

static PERLIN_HASH: [u8; 257] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180, 151,
];
static PERLIN_GRAD: [[f32; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
fn plerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}
fn grad(hash: u8, x: f32, y: f32, z: f32) -> f32 {
    let g = PERLIN_GRAD[(hash & 15) as usize];
    g[0] * x + g[1] * y + g[2] * z
}

pub fn perlin(x: f32, y: f32, z: f32) -> f32 {
    let (xflr, yflr, zflr) = (x.floor(), y.floor(), z.floor());
    let xi = (xflr as i32 & 255) as usize;
    let yi = (yflr as i32 & 255) as usize;
    let zi = (zflr as i32 & 255) as usize;
    let (xf, yf, zf) = (x - xflr, y - yflr, z - zflr);
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let p = &PERLIN_HASH;
    let a = (p[xi] as usize + yi) & 255;
    let aa = (p[a] as usize + zi) & 255;
    let ab = (p[a + 1] as usize + zi) & 255;
    let b = (p[xi + 1] as usize + yi) & 255;
    let ba = (p[b] as usize + zi) & 255;
    let bb = (p[b + 1] as usize + zi) & 255;
    let la = plerp(u, grad(p[aa], xf, yf, zf), grad(p[ba], xf - 1.0, yf, zf));
    let lb = plerp(
        u,
        grad(p[ab], xf, yf - 1.0, zf),
        grad(p[bb], xf - 1.0, yf - 1.0, zf),
    );
    let la1 = plerp(
        u,
        grad(p[aa + 1], xf, yf, zf - 1.0),
        grad(p[ba + 1], xf - 1.0, yf, zf - 1.0),
    );
    let lb1 = plerp(
        u,
        grad(p[ab + 1], xf, yf - 1.0, zf - 1.0),
        grad(p[bb + 1], xf - 1.0, yf - 1.0, zf - 1.0),
    );
    plerp(w, plerp(v, la, lb), plerp(v, la1, lb1))
}

unsafe fn noise(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = tonumberx(l, 1);
        let y = tonumberx(l, 2);
        let z = tonumberx(l, 3);
        if x.is_none() {
            return Err(typeerror(l, 1, "number"));
        }
        if y.is_none() && type_(l, 2) > 0 {
            return Err(typeerror(l, 2, "number"));
        }
        if z.is_none() && type_(l, 3) > 0 {
            return Err(typeerror(l, 3, "number"));
        }
        let r = perlin(
            x.unwrap() as f32,
            y.unwrap_or(0.0) as f32,
            z.unwrap_or(0.0) as f32,
        );
        pushnumber(l, r as f64);
        Ok(1)
    }
}

unsafe fn clamp(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checknumber(l, 1)?;
        let min = checknumber(l, 2)?;
        let max = checknumber(l, 3)?;
        if !(min <= max) {
            return Err(argerror(l, 3, "max must be greater than or equal to min"));
        }
        let r = if v < min { min } else { v };
        pushnumber(l, if r > max { max } else { r });
        Ok(1)
    }
}

unsafe fn map(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = checknumber(l, 1)?;
        let inmin = checknumber(l, 2)?;
        let inmax = checknumber(l, 3)?;
        let outmin = checknumber(l, 4)?;
        let outmax = checknumber(l, 5)?;
        pushnumber(
            l,
            outmin + (x - inmin) * (outmax - outmin) / (inmax - inmin),
        );
        Ok(1)
    }
}

unsafe fn lerp(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checknumber(l, 1)?;
        let b = checknumber(l, 2)?;
        let t = checknumber(l, 3)?;
        pushnumber(l, if t == 1.0 { b } else { a + (b - a) * t });
        Ok(1)
    }
}

unsafe fn isnan(l: *mut State) -> VResult<i32> {
    unsafe {
        pushboolean(l, checknumber(l, 1)?.is_nan());
        Ok(1)
    }
}
unsafe fn isinf(l: *mut State) -> VResult<i32> {
    unsafe {
        pushboolean(l, checknumber(l, 1)?.is_infinite());
        Ok(1)
    }
}
unsafe fn isfinite(l: *mut State) -> VResult<i32> {
    unsafe {
        pushboolean(l, checknumber(l, 1)?.is_finite());
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        let mut seed = encodepointer(l, l as usize);
        seed ^= asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        pcg32_seed(&mut (*(*l).global).rngstate, seed);
        library(
            l,
            "math",
            &[
                ("abs", abs),
                ("acos", acos),
                ("asin", asin),
                ("atan2", atan2),
                ("atan", atan),
                ("ceil", ceil),
                ("cosh", cosh),
                ("cos", cos),
                ("deg", deg),
                ("exp", exp),
                ("floor", floor),
                ("fmod", fmod),
                ("frexp", frexp_fn),
                ("ldexp", ldexp_fn),
                ("log10", log10),
                ("log", log),
                ("max", max),
                ("min", min),
                ("modf", modf),
                ("pow", pow),
                ("rad", rad),
                ("random", random),
                ("randomseed", randomseed),
                ("sinh", sinh),
                ("sin", sin),
                ("sqrt", sqrt),
                ("tanh", tanh),
                ("tan", tan),
                ("noise", noise),
                ("clamp", clamp),
                ("sign", sign),
                ("round", round),
                ("map", map),
                ("lerp", lerp),
                ("isnan", isnan),
                ("isinf", isinf),
                ("isfinite", isfinite),
            ],
        )?;
        for (name, v) in [
            ("pi", PI),
            ("huge", f64::INFINITY),
            ("nan", f64::NAN),
            ("e", std::f64::consts::E),
            ("phi", std::f64::consts::GOLDEN_RATIO),
            ("sqrt2", std::f64::consts::SQRT_2),
            ("tau", std::f64::consts::TAU),
        ] {
            pushnumber(l, v);
            setfield(l, -2, name)?;
        }
        pop(l, 1);
        Ok(())
    }
}
