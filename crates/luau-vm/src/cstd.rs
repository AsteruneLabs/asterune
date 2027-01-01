#[derive(Clone, Copy, Debug)]
pub enum Arg<'a> {
    Char(u8),
    Signed(i64),
    Unsigned(u64),
    Float(f64),
    Text(&'a [u8]),
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    conversion: u8,
}

impl Spec {
    fn parse(form: &[u8]) -> Self {
        let mut spec = Spec::default();
        let mut rest = form[1..].iter().copied().peekable();
        while let Some(flag) = rest.next_if(|c| b"-+ #0".contains(c)) {
            match flag {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alternate = true,
                _ => spec.zero = true,
            }
        }
        let number = |rest: &mut std::iter::Peekable<_>| {
            let mut value = 0;
            while let Some(digit) = rest.next_if(u8::is_ascii_digit) {
                value = value * 10 + usize::from(digit - b'0');
            }
            value
        };
        spec.width = number(&mut rest);
        if rest.next_if_eq(&b'.').is_some() {
            spec.precision = Some(number(&mut rest));
        }
        spec.conversion = rest.find(|c| *c != b'l').unwrap_or(0);
        spec
    }

    fn sign(&self, negative: bool) -> &'static [u8] {
        match (negative, self.plus, self.space) {
            (true, ..) => b"-",
            (_, true, _) => b"+",
            (_, _, true) => b" ",
            _ => b"",
        }
    }

    fn pad(&self, out: &mut Vec<u8>, prefix: &[u8], body: &[u8], zeros: bool) {
        let fill = self.width.saturating_sub(prefix.len() + body.len());
        let (before, inside, after) = match (self.left, zeros) {
            (true, _) => (0, 0, fill),
            (_, true) => (0, fill, 0),
            _ => (fill, 0, 0),
        };
        out.resize(out.len() + before, b' ');
        out.extend_from_slice(prefix);
        out.resize(out.len() + inside, b'0');
        out.extend_from_slice(body);
        out.resize(out.len() + after, b' ');
    }

    fn integer(&self, out: &mut Vec<u8>, prefix: &[u8], digits: String) {
        let digits = match (self.precision, digits.as_str()) {
            (Some(0), "0") => String::new(),
            _ => digits,
        };
        let digits = format!("{digits:0>least$}", least = self.precision.unwrap_or(0));
        self.pad(
            out,
            prefix,
            digits.as_bytes(),
            self.zero && self.precision.is_none(),
        );
    }
}

pub fn format(out: &mut Vec<u8>, form: &[u8], arg: Arg) {
    let spec = Spec::parse(form);
    match arg {
        Arg::Char(c) => spec.pad(out, b"", &[c], false),
        Arg::Signed(value) => {
            spec.integer(out, spec.sign(value < 0), value.unsigned_abs().to_string())
        }
        Arg::Unsigned(value) => {
            let mut digits = match spec.conversion {
                b'o' => format!("{value:o}"),
                b'x' => format!("{value:x}"),
                b'X' => format!("{value:X}"),
                _ => value.to_string(),
            };
            let mut prefix: &[u8] = b"";
            if spec.alternate {
                match spec.conversion {
                    b'x' if value != 0 => prefix = b"0x",
                    b'X' if value != 0 => prefix = b"0X",
                    b'o' if spec.precision.unwrap_or(0) <= digits.len() => {
                        if value != 0 {
                            digits.insert(0, '0');
                        } else if spec.precision == Some(0) {
                            return spec.pad(out, b"", b"0", false);
                        }
                    }
                    _ => {}
                }
            }
            spec.integer(out, prefix, digits);
        }
        Arg::Float(value) => {
            let mut body = float(&spec, value.abs());
            if spec.conversion.is_ascii_uppercase() {
                body.make_ascii_uppercase();
            }
            spec.pad(
                out,
                spec.sign(value.is_sign_negative()),
                body.as_bytes(),
                spec.zero && value.is_finite(),
            );
        }
        Arg::Text(text) => {
            let text = text.split(|c| *c == 0).next().unwrap_or_default();
            let length = spec.precision.unwrap_or(text.len()).min(text.len());
            spec.pad(out, b"", &text[..length], false);
        }
    }
}

fn float(spec: &Spec, value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return "inf".into();
    }
    let precision = spec.precision.unwrap_or(6);
    match spec.conversion.to_ascii_lowercase() {
        b'f' => fixed(value, precision, spec.alternate),
        b'e' => scientific(value, precision, spec.alternate),
        _ => {
            let digits = precision.max(1);
            let rounded = format!("{value:.*e}", digits - 1);
            let exponent: i32 = rounded
                .split_once('e')
                .and_then(|(_, exponent)| exponent.parse().ok())
                .unwrap_or(0);
            let (mut text, tail) = if exponent < -4 || exponent >= digits as i32 {
                let text = scientific(value, digits - 1, spec.alternate);
                let at = text.find('e').unwrap_or(text.len());
                (text[..at].to_owned(), text[at..].to_owned())
            } else {
                let places = (digits as i32 - 1 - exponent) as usize;
                (fixed(value, places, spec.alternate), String::new())
            };
            if !spec.alternate && text.contains('.') {
                text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
            }
            text + &tail
        }
    }
}

fn fixed(value: f64, precision: usize, point: bool) -> String {
    let dot = if point && precision == 0 { "." } else { "" };
    format!("{value:.precision$}{dot}")
}

fn scientific(value: f64, precision: usize, point: bool) -> String {
    let text = format!("{value:.precision$e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let dot = if point && precision == 0 { "." } else { "" };
    let (sign, exponent) = match exponent.strip_prefix('-') {
        Some(exponent) => ('-', exponent),
        None => ('+', exponent),
    };
    format!("{digits}{dot}e{sign}{exponent:0>2}")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub struct tm {
    pub tm_sec: i32,
    pub tm_min: i32,
    pub tm_hour: i32,
    pub tm_mday: i32,
    pub tm_mon: i32,
    pub tm_year: i32,
    pub tm_wday: i32,
    pub tm_yday: i32,
    pub tm_isdst: i32,
}

const DAY: i64 = 86_400;

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year + month.div_euclid(12);
    let month = month.rem_euclid(12);
    let year = if month < 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 10) % 12) + 2) / 5;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year + day - 1 - 719_468
}

pub fn timegm(tm: &tm) -> i64 {
    days_from_civil(
        i64::from(tm.tm_year) + 1900,
        i64::from(tm.tm_mon),
        i64::from(tm.tm_mday),
    ) * DAY
        + i64::from(tm.tm_hour) * 3600
        + i64::from(tm.tm_min) * 60
        + i64::from(tm.tm_sec)
}

pub fn gmtime(time: i64) -> Option<tm> {
    let (days, seconds) = (time.div_euclid(DAY), time.rem_euclid(DAY));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * of_year + 2) / 153;
    let month = (from_march + 2) % 12;
    let year = era * 400 + year_of_era + i64::from(month < 2);
    Some(tm {
        tm_sec: (seconds % 60) as i32,
        tm_min: (seconds / 60 % 60) as i32,
        tm_hour: (seconds / 3600) as i32,
        tm_mday: (of_year - (153 * from_march + 2) / 5 + 1) as i32,
        tm_mon: month as i32,
        tm_year: i32::try_from(year - 1900).ok()?,
        tm_wday: (days + 4).rem_euclid(7) as i32,
        tm_yday: (days - days_from_civil(year, 0, 1)) as i32,
        tm_isdst: 0,
    })
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn strftime(conversion: u8, tm: &tm, zone: &str) -> String {
    let name =
        |names: &[&'static str], index: i32| names.get(index as usize).copied().unwrap_or("?");
    let hour12 = (tm.tm_hour + 11) % 12 + 1;
    let year = i64::from(tm.tm_year) + 1900;
    match conversion {
        b'a' => name(&DAYS, tm.tm_wday)[..3].into(),
        b'A' => name(&DAYS, tm.tm_wday).into(),
        b'b' => name(&MONTHS, tm.tm_mon)[..3].into(),
        b'B' => name(&MONTHS, tm.tm_mon).into(),
        b'c' => format!(
            "{} {} {:2} {:02}:{:02}:{:02} {year}",
            strftime(b'a', tm, zone),
            strftime(b'b', tm, zone),
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        ),
        b'd' => format!("{:02}", tm.tm_mday),
        b'H' => format!("{:02}", tm.tm_hour),
        b'I' => format!("{hour12:02}"),
        b'j' => format!("{:03}", tm.tm_yday + 1),
        b'm' => format!("{:02}", tm.tm_mon + 1),
        b'M' => format!("{:02}", tm.tm_min),
        b'p' => if tm.tm_hour < 12 { "AM" } else { "PM" }.into(),
        b'S' => format!("{:02}", tm.tm_sec),
        b'U' => format!("{:02}", (tm.tm_yday + 7 - tm.tm_wday) / 7),
        b'w' => tm.tm_wday.to_string(),
        b'W' => format!("{:02}", (tm.tm_yday + 7 - (tm.tm_wday + 6) % 7) / 7),
        b'x' => format!(
            "{:02}/{:02}/{:02}",
            tm.tm_mon + 1,
            tm.tm_mday,
            year.rem_euclid(100)
        ),
        b'X' => format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec),
        b'y' => format!("{:02}", year.rem_euclid(100)),
        b'Y' => year.to_string(),
        b'z' | b'Z' => zone.into(),
        _ => "%".into(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn c_format(form: &str, arg: Arg) -> String {
        let form = std::ffi::CString::new(form).unwrap();
        let mut buffer = [0u8; 512];
        let at = buffer.as_mut_ptr().cast();
        let text;
        let length = unsafe {
            match arg {
                Arg::Char(c) => libc::snprintf(at, 512, form.as_ptr(), i32::from(c)),
                Arg::Signed(value) => libc::snprintf(at, 512, form.as_ptr(), value),
                Arg::Unsigned(value) => libc::snprintf(at, 512, form.as_ptr(), value),
                Arg::Float(value) => libc::snprintf(at, 512, form.as_ptr(), value),
                Arg::Text(value) => {
                    text = std::ffi::CString::new(value).unwrap();
                    libc::snprintf(at, 512, form.as_ptr(), text.as_ptr())
                }
            }
        };
        String::from_utf8_lossy(&buffer[..length as usize]).into_owned()
    }

    #[test]
    fn conversions_match_c_library() {
        let mut args = vec![Arg::Char(b'x'), Arg::Text(b"lantern"), Arg::Text(b"")];
        args.extend([0, 1, -1, 42, i64::MAX, i64::MIN].map(Arg::Signed));
        args.extend([0, 1, 8, 255, u64::MAX].map(Arg::Unsigned));
        args.extend(
            [
                0.0,
                -0.0,
                1.0,
                0.5,
                1.5,
                2.5,
                -2.675,
                0.1,
                9.995,
                99999.5,
                999999.5,
                1e-5,
                0.00012345,
                123456789.0,
                1e15,
                1e16,
                1e100,
                5e-324,
                f64::MAX,
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ]
            .map(Arg::Float),
        );
        let mut checked = 0;
        for flags in [
            "", "-", "+", " ", "#", "0", "-+", "+0", " 0", "#0", "-0", "+ ",
        ] {
            for size in ["", "1", "12", ".", ".0", ".1", ".3", ".17", "12.4", "8.0"] {
                for arg in &args {
                    let conversions = match arg {
                        Arg::Char(_) => "c",
                        Arg::Signed(_) => "di",
                        Arg::Unsigned(_) => "ouxX",
                        Arg::Float(_) if flags.contains('#') => "eEf",
                        Arg::Float(_) => "eEfgG",
                        Arg::Text(_) => "s",
                    };
                    let long = match arg {
                        Arg::Signed(_) | Arg::Unsigned(_) => "ll",
                        _ => "",
                    };
                    for conversion in conversions.chars() {
                        let form = format!("%{flags}{size}{long}{conversion}");
                        let mut out = Vec::new();
                        format(&mut out, form.as_bytes(), *arg);
                        assert_eq!(
                            String::from_utf8_lossy(&out),
                            c_format(&form, *arg),
                            "{form:?} of {arg:?}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 10_000, "{checked}");
    }

    #[test]
    fn alternate_g_keeps_trailing_zeros() {
        for (form, value, expected) in [
            ("%#g", 1.0, "1.00000"),
            ("%#.3g", 999_999.5, "1.00e+06"),
            ("%#.0g", 2.0, "2."),
            ("%#g", 0.0001, "0.000100000"),
        ] {
            let mut out = Vec::new();
            format(&mut out, form.as_bytes(), Arg::Float(value));
            assert_eq!(String::from_utf8_lossy(&out), expected, "{form} of {value}");
        }
    }

    #[test]
    fn calendar_and_strftime_match_c_library() {
        for time in (-5_000_000_000..6_800_000_000).step_by(39_916_801) {
            let ours = gmtime(time).unwrap();
            let mut theirs: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::gmtime_r(&time, &mut theirs) };
            assert_eq!(
                [
                    ours.tm_sec,
                    ours.tm_min,
                    ours.tm_hour,
                    ours.tm_mday,
                    ours.tm_mon,
                    ours.tm_year,
                    ours.tm_wday,
                    ours.tm_yday,
                ],
                [
                    theirs.tm_sec,
                    theirs.tm_min,
                    theirs.tm_hour,
                    theirs.tm_mday,
                    theirs.tm_mon,
                    theirs.tm_year,
                    theirs.tm_wday,
                    theirs.tm_yday,
                ],
                "{time}"
            );
            assert_eq!(timegm(&ours), time);
            for conversion in *b"aAbBcdHIjmMpSUwWxXyYZ%" {
                let form = [b'%', conversion, 0];
                let mut buffer = [0u8; 64];
                let length = unsafe {
                    libc::strftime(
                        buffer.as_mut_ptr().cast(),
                        64,
                        form.as_ptr().cast(),
                        &theirs,
                    )
                };
                assert_eq!(
                    strftime(conversion, &ours, "GMT").as_bytes(),
                    &buffer[..length],
                    "%{} at {time}",
                    conversion as char
                );
            }
        }
    }

    #[test]
    fn out_of_range_date_fields_carry_over() {
        let new_year = tm {
            tm_year: 124,
            tm_mon: 11,
            tm_mday: 32,
            ..Default::default()
        };
        assert_eq!(timegm(&new_year), 1_735_689_600);
        let february = tm {
            tm_year: 124,
            tm_mon: 13,
            tm_mday: 1,
            ..Default::default()
        };
        assert_eq!(timegm(&february), 1_738_368_000);
    }
}
