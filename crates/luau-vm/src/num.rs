#[inline]
pub fn whole2buf(n: f64, buf: &mut [u8; 20]) -> Option<usize> {
    const PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324\
        25262728293031323334353637383940414243444546474849\
        50515253545556575859606162636465666768697071727374\
        75767778798081828384858687888990919293949596979899";
    let a = n.abs();
    let mut v = a as u64;
    if v as f64 != a || v >= 1_000_000_000_000_000 {
        return None;
    }
    let mut i = buf.len();
    // SAFETY: 15 digits and a sign fit in 20 bytes, and `v % 100` is a pair
    unsafe {
        while v >= 100 {
            let pair = (v % 100) as usize * 2;
            v /= 100;
            i -= 2;
            *buf.get_unchecked_mut(i) = *PAIRS.get_unchecked(pair);
            *buf.get_unchecked_mut(i + 1) = *PAIRS.get_unchecked(pair + 1);
        }
        if v >= 10 {
            let pair = v as usize * 2;
            i -= 2;
            *buf.get_unchecked_mut(i) = *PAIRS.get_unchecked(pair);
            *buf.get_unchecked_mut(i + 1) = *PAIRS.get_unchecked(pair + 1);
        } else {
            i -= 1;
            *buf.get_unchecked_mut(i) = b'0' + v as u8;
        }
        if n.is_sign_negative() {
            i -= 1;
            *buf.get_unchecked_mut(i) = b'-';
        }
    }
    Some(i)
}

pub fn num2str(n: f64, out: &mut Vec<u8>) {
    let mut whole = [0; 20];
    if let Some(start) = whole2buf(n, &mut whole) {
        crate::string::append(out, &whole[start..]);
        return;
    }
    if n.is_nan() {
        out.extend_from_slice(b"nan");
        return;
    }
    if n.is_infinite() {
        out.extend_from_slice(if n < 0.0 { b"-inf" } else { b"inf" });
        return;
    }
    if n.is_sign_negative() {
        out.push(b'-');
    }
    let a = n.abs();
    let mut ryu_buf = ryu::Buffer::new();
    let text = ryu_buf.format_finite(a).as_bytes();
    let (mantissa, written_exp) = match text.iter().position(|&c| c == b'e') {
        Some(e) => {
            let exp: i32 = std::str::from_utf8(&text[e + 1..])
                .unwrap()
                .parse()
                .unwrap();
            (&text[..e], exp)
        }
        None => (text, 0),
    };
    let point = mantissa
        .iter()
        .position(|&c| c == b'.')
        .unwrap_or(mantissa.len()) as i32;
    let mut dec_buf = [0u8; 24];
    let mut declen = 0usize;
    let mut exp = point - 1 + written_exp;
    for &c in mantissa {
        if c == b'.' {
            continue;
        }
        if declen == 0 && c == b'0' {
            exp -= 1;
            continue;
        }
        dec_buf[declen] = c;
        declen += 1;
    }
    while declen > 1 && dec_buf[declen - 1] == b'0' {
        declen -= 1;
    }
    let dec = &dec_buf[..declen];
    let declen = declen as i32;
    let dot = exp + 1;
    if (-5..=21).contains(&dot) {
        if dot <= 0 {
            out.extend_from_slice(b"0.");
            out.extend(std::iter::repeat_n(b'0', (-dot) as usize));
            out.extend_from_slice(dec);
            trimzero(out);
        } else if dot == declen {
            out.extend_from_slice(dec);
        } else if dot < declen {
            out.extend_from_slice(&dec[..dot as usize]);
            out.push(b'.');
            out.extend_from_slice(&dec[dot as usize..]);
            trimzero(out);
        } else {
            out.extend_from_slice(dec);
            out.extend(std::iter::repeat_n(b'0', (dot - declen) as usize));
        }
    } else {
        out.push(dec[0]);
        out.push(b'.');
        out.extend_from_slice(&dec[1..]);
        trimzero(out);
        if out.last() == Some(&b'.') {
            out.pop();
        }
        let e = dot - 1;
        out.push(b'e');
        out.push(if e < 0 { b'-' } else { b'+' });
        let mut v = e.unsigned_abs();
        if v >= 100 {
            out.push(b'0' + (v / 100) as u8);
            v %= 100;
        }
        out.push(b'0' + (v / 10) as u8);
        out.push(b'0' + (v % 10) as u8);
    }
}

fn trimzero(out: &mut Vec<u8>) {
    while out.last() == Some(&b'0') {
        out.pop();
    }
}

pub fn num2string(n: f64) -> String {
    let mut out = Vec::with_capacity(24);
    num2str(n, &mut out);
    String::from_utf8(out).unwrap()
}

pub fn int2str(l: i64) -> String {
    l.to_string()
}

#[inline]
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn plain_decimal(s: &[u8]) -> Option<f64> {
    const POWERS: [f64; 16] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
    ];
    if s.is_empty() || s.len() > 16 {
        return None;
    }
    let (mut digits, mut mantissa, mut fraction) = (0, 0u64, None);
    for (at, &c) in s.iter().enumerate() {
        if c.is_ascii_digit() {
            mantissa = mantissa * 10 + (c - b'0') as u64;
            digits += 1;
        } else if c == b'.' && fraction.is_none() {
            fraction = Some(at + 1);
        } else {
            return None;
        }
    }
    if digits == 0 || digits > 15 {
        return None;
    }
    let scale = fraction.map_or(0, |start| s.len() - start);
    Some(mantissa as f64 / POWERS[scale])
}

pub fn strtod(s: &[u8]) -> (f64, usize) {
    if let Some(n) = plain_decimal(s) {
        return (n, s.len());
    }
    let mut i = 0;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    let start = i;
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let rest = &s[i..];
    let lower = |n: usize| -> [u8; 8] {
        let mut out = [0; 8];
        for (to, c) in out.iter_mut().zip(rest.iter().take(n)) {
            *to = c.to_ascii_lowercase();
        }
        out
    };
    if lower(8) == *b"infinity" {
        return (
            if neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            },
            i + 8,
        );
    }
    if lower(3) == *b"inf\0\0\0\0\0" {
        return (
            if neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            },
            i + 3,
        );
    }
    if lower(3) == *b"nan\0\0\0\0\0" {
        let mut j = i + 3;
        if j < s.len() && s[j] == b'(' {
            let mut k = j + 1;
            while k < s.len() && (s[k].is_ascii_alphanumeric() || s[k] == b'_') {
                k += 1;
            }
            if k < s.len() && s[k] == b')' {
                j = k + 1;
            }
        }
        return (f64::NAN, j);
    }
    if rest.len() >= 2 && rest[0] == b'0' && (rest[1] == b'x' || rest[1] == b'X') {
        let mut j = 2;
        let mut mant: f64 = 0.0;
        let mut any = false;
        let mut exp: i32 = 0;
        while j < rest.len() && rest[j].is_ascii_hexdigit() {
            mant = mant * 16.0 + (rest[j] as char).to_digit(16).unwrap() as f64;
            any = true;
            j += 1;
        }
        if j < rest.len() && rest[j] == b'.' {
            j += 1;
            while j < rest.len() && rest[j].is_ascii_hexdigit() {
                mant = mant * 16.0 + (rest[j] as char).to_digit(16).unwrap() as f64;
                exp -= 4;
                any = true;
                j += 1;
            }
        }
        if !any {
            return (if neg { -0.0 } else { 0.0 }, i + 1);
        }
        if j < rest.len() && (rest[j] == b'p' || rest[j] == b'P') {
            let mut k = j + 1;
            let mut eneg = false;
            if k < rest.len() && (rest[k] == b'+' || rest[k] == b'-') {
                eneg = rest[k] == b'-';
                k += 1;
            }
            if k < rest.len() && rest[k].is_ascii_digit() {
                let mut e: i32 = 0;
                while k < rest.len() && rest[k].is_ascii_digit() {
                    e = e.saturating_mul(10).saturating_add((rest[k] - b'0') as i32);
                    k += 1;
                }
                exp = exp.saturating_add(if eneg { -e } else { e });
                j = k;
            }
        }
        let v = mant * 2f64.powi(exp);
        return (if neg { -v } else { v }, i + j);
    }
    let mut j = 0;
    let mut digits = false;
    while j < rest.len() && rest[j].is_ascii_digit() {
        j += 1;
        digits = true;
    }
    if j < rest.len() && rest[j] == b'.' {
        j += 1;
        while j < rest.len() && rest[j].is_ascii_digit() {
            j += 1;
            digits = true;
        }
    }
    if !digits {
        return (0.0, 0);
    }
    let mantissa_end = j;
    if j < rest.len() && (rest[j] == b'e' || rest[j] == b'E') {
        let mut k = j + 1;
        if k < rest.len() && (rest[k] == b'+' || rest[k] == b'-') {
            k += 1;
        }
        if k < rest.len() && rest[k].is_ascii_digit() {
            while k < rest.len() && rest[k].is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    let _ = mantissa_end;
    let text = std::str::from_utf8(&s[start..i + j]).unwrap();
    let text = text.strip_prefix('+').unwrap_or(text);
    let text = if text.ends_with('.') || text.starts_with('.') || text.starts_with("-.") {
        text
    } else {
        text
    };
    match text.parse::<f64>() {
        Ok(v) => (v, i + j),
        Err(_) => (0.0, 0),
    }
}

pub fn str2d(s: &[u8]) -> Option<f64> {
    let (mut v, n) = strtod(s);
    if n == 0 {
        return None;
    }
    let mut end = n;
    if end < s.len() && (s[end] == b'x' || s[end] == b'X') {
        let (u, m) = strtoul(s, 16);
        v = u as f64;
        end = m;
    }
    while end < s.len() && is_space(s[end]) {
        end += 1;
    }
    if end != s.len() { None } else { Some(v) }
}

pub fn strtoul(s: &[u8], base: u32) -> (u64, usize) {
    let mut i = 0;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    if base == 16
        && i + 1 < s.len()
        && s[i] == b'0'
        && (s[i + 1] == b'x' || s[i + 1] == b'X')
        && i + 2 < s.len()
        && (s[i + 2] as char).is_ascii_hexdigit()
    {
        i += 2;
    }
    let start = i;
    let mut v: u64 = 0;
    let mut overflow = false;
    while i < s.len() {
        let Some(d) = (s[i] as char).to_digit(base) else {
            break;
        };
        match v
            .checked_mul(base as u64)
            .and_then(|x| x.checked_add(d as u64))
        {
            Some(x) => v = x,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    if overflow {
        v = u64::MAX;
    }
    (if neg { v.wrapping_neg() } else { v }, i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_format_matches_upstream() {
        for (n, s) in [
            (0.1, "0.1"),
            (1.0, "1"),
            (-0.0, "-0"),
            (100.0, "100"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012.0, "123456789012"),
            (0.000001, "0.000001"),
            (1e-7, "1e-07"),
            (1.5e-7, "1.5e-07"),
            (1e100, "1e+100"),
            (3.25159, "3.25159"),
            (f64::INFINITY, "inf"),
            (2.0f64.powi(53), "9007199254740992"),
        ] {
            assert_eq!(num2string(n), s, "{n}");
        }
    }

    #[test]
    fn number_parse_matches_strtod() {
        assert_eq!(str2d(b"10"), Some(10.0));
        assert_eq!(str2d(b"  0x10  "), Some(16.0));
        assert_eq!(str2d(b"1e5"), Some(1e5));
        assert_eq!(str2d(b"1e"), None);
        assert_eq!(str2d(b"inf"), Some(f64::INFINITY));
        assert_eq!(str2d(b".5"), Some(0.5));
        assert_eq!(str2d(b"5."), Some(5.0));
        assert_eq!(str2d(b""), None);
        assert_eq!(str2d(b"abc"), None);
    }
}
