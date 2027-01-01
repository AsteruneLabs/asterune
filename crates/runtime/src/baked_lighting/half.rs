pub fn f16_bits(value: f32) -> u16 {
    let value = if value.is_finite() {
        value.clamp(0.0, 65_504.0)
    } else {
        0.0
    };
    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    if exponent <= 0 {
        if exponent < -10 {
            return 0;
        }
        let full = mantissa | 0x80_0000;
        let shift = (14 - exponent) as u32;
        return ((full + (1 << (shift - 1))) >> shift) as u16;
    }
    let rounded = ((exponent as u32) << 10) + ((mantissa + 0x1000) >> 13);
    rounded.min(0x7bff) as u16
}

pub fn f16_value(bits: u16) -> f32 {
    let exponent = u32::from((bits >> 10) & 0x1f);
    let mantissa = u32::from(bits & 0x3ff);
    let magnitude = if exponent == 0 {
        mantissa as f32 * (1.0 / 16_777_216.0)
    } else if exponent == 31 {
        f32::INFINITY
    } else {
        f32::from_bits(((exponent + 127 - 15) << 23) | (mantissa << 13))
    };
    if bits & 0x8000 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

const RGB9E5_MANTISSA_BITS: i32 = 9;
const RGB9E5_EXPONENT_BIAS: i32 = 15;
const RGB9E5_MAX_EXPONENT: i32 = 31;
const RGB9E5_MAX: f32 = 65_408.0;

pub fn rgb9e5(rgb: [f32; 3]) -> u32 {
    let clamp = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, RGB9E5_MAX)
        } else {
            0.0
        }
    };
    let [r, g, b] = rgb.map(clamp);
    let largest = r.max(g).max(b);
    if largest <= 0.0 {
        return 0;
    }
    let mut exponent =
        (largest.log2().floor() as i32).max(-RGB9E5_EXPONENT_BIAS - 1) + 1 + RGB9E5_EXPONENT_BIAS;
    let mut scale = 2.0_f32.powi(exponent - RGB9E5_EXPONENT_BIAS - RGB9E5_MANTISSA_BITS);
    if (largest / scale + 0.5).floor() as i32 == 1 << RGB9E5_MANTISSA_BITS {
        exponent += 1;
        scale *= 2.0;
    }
    let exponent = exponent.clamp(0, RGB9E5_MAX_EXPONENT);
    let quantize = |value: f32| ((value / scale + 0.5).floor() as u32).min(511);
    quantize(r) | quantize(g) << 9 | quantize(b) << 18 | (exponent as u32) << 27
}

pub fn rgb9e5_value(packed: u32) -> [f32; 3] {
    let exponent = (packed >> 27) as i32;
    let scale = 2.0_f32.powi(exponent - RGB9E5_EXPONENT_BIAS - RGB9E5_MANTISSA_BITS);
    [
        (packed & 511) as f32 * scale,
        ((packed >> 9) & 511) as f32 * scale,
        ((packed >> 18) & 511) as f32 * scale,
    ]
}
