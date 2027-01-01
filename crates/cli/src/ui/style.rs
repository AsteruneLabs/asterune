use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorLevel {
    None,
    Ansi16,
    Ansi256,
    TrueColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    const fn hex(value: u32) -> Rgb {
        Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let lerp = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Rgb(
            lerp(self.0, other.0),
            lerp(self.1, other.1),
            lerp(self.2, other.2),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tone {
    pub dark: Rgb,
    pub light: Rgb,
    pub ansi: u8,
}

const fn tone(dark: u32, light: u32, ansi: u8) -> Tone {
    Tone {
        dark: Rgb::hex(dark),
        light: Rgb::hex(light),
        ansi,
    }
}

pub const VIOLET_1: Tone = tone(0x7b72e8, 0x5b4fd6, 13);
pub const VIOLET_2: Tone = tone(0x5b4fd6, 0x4b3fc4, 5);
pub const VIOLET_3: Tone = tone(0x3d3399, 0x3d3399, 5);
pub const ACCENT: Tone = tone(0xa49df6, 0x4b3fc4, 13);
pub const OK: Tone = tone(0x7bd88f, 0x2b8a3e, 10);
pub const EMBER: Tone = tone(0xf2a160, 0xb85a16, 11);
pub const ERROR: Tone = tone(0xf47f8c, 0xb4283c, 9);
pub const TEXT_2: Tone = tone(0xaba6c6, 0x47435f, 7);
pub const TEXT_3: Tone = tone(0x78739c, 0x726d8e, 8);
pub const LINE: Tone = tone(0x433d62, 0xbab3d6, 8);
pub const CODE_FN: Tone = tone(0x8fd3e8, 0x1d6a85, 14);
pub const CODE_STR: Tone = tone(0xf2b47e, 0x9c4a12, 3);
pub const CODE_TYPE: Tone = tone(0x9be0b0, 0x2b7a4b, 2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Tone>,
    pub bold: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        fg: None,
        bold: false,
    };

    pub const fn fg(tone: Tone) -> Style {
        Style {
            fg: Some(tone),
            ..Style::PLAIN
        }
    }

    pub const fn bold(self) -> Style {
        Style { bold: true, ..self }
    }

    pub fn prefix(&self) -> String {
        let ui = super::ui();
        sgr(self, ui.level, ui.light)
    }

    pub fn paint<T: fmt::Display>(self, value: T) -> Painted<T> {
        Painted { style: self, value }
    }
}

pub fn sgr(style: &Style, level: ColorLevel, light: bool) -> String {
    if level == ColorLevel::None {
        return String::new();
    }
    let mut codes: Vec<String> = Vec::new();
    if style.bold {
        codes.push("1".into());
    }
    if let Some(tone) = style.fg {
        codes.push(color_code(tone, level, light));
    }
    if codes.is_empty() {
        return String::new();
    }
    format!("\x1b[{}m", codes.join(";"))
}

pub fn rgb_code(rgb: Rgb, level: ColorLevel, background: bool) -> String {
    let base = if background { 48 } else { 38 };
    match level {
        ColorLevel::TrueColor => format!("{base};2;{};{};{}", rgb.0, rgb.1, rgb.2),
        _ => format!("{base};5;{}", ansi256(rgb)),
    }
}

fn color_code(tone: Tone, level: ColorLevel, light: bool) -> String {
    let rgb = if light { tone.light } else { tone.dark };
    match level {
        ColorLevel::None => String::new(),
        ColorLevel::Ansi16 if tone.ansi >= 8 => (90 + u32::from(tone.ansi - 8)).to_string(),
        ColorLevel::Ansi16 => (30 + u32::from(tone.ansi)).to_string(),
        _ => rgb_code(rgb, level, false),
    }
}

pub fn ansi256(Rgb(r, g, b): Rgb) -> u8 {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |value: u8| {
        STEPS
            .iter()
            .enumerate()
            .min_by_key(|(_, step)| (i32::from(**step) - i32::from(value)).abs())
            .map_or(0, |(index, _)| index as u8)
    };
    let (ri, gi, bi) = (nearest(r), nearest(g), nearest(b));
    let cube = Rgb(STEPS[ri as usize], STEPS[gi as usize], STEPS[bi as usize]);
    let grey_level = ((u32::from(r) + u32::from(g) + u32::from(b)) / 3) as u8;
    let grey_index = if grey_level < 8 {
        0
    } else {
        ((grey_level - 8) / 10).min(23)
    };
    let grey_value = 8 + grey_index * 10;
    let distance = |c: Rgb| {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(c.0, r) + d(c.1, g) + d(c.2, b)
    };
    if distance(Rgb(grey_value, grey_value, grey_value)) < distance(cube) {
        232 + grey_index
    } else {
        16 + 36 * ri + 6 * gi + bi
    }
}

pub struct Painted<T> {
    style: Style,
    value: T,
}

impl<T: fmt::Display> fmt::Display for Painted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = self.style.prefix();
        if prefix.is_empty() {
            return self.value.fmt(f);
        }
        f.write_str(&prefix)?;
        self.value.fmt(f)?;
        f.write_str("\x1b[0m")
    }
}

pub fn accent<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(ACCENT).paint(value)
}

pub fn brand<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(VIOLET_1).bold().paint(value)
}

pub fn ok<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(OK).paint(value)
}

pub fn warn<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(EMBER).paint(value)
}

pub fn error<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(ERROR).paint(value)
}

pub fn muted<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(TEXT_2).paint(value)
}

pub fn faint<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(TEXT_3).paint(value)
}

pub fn strong<T: fmt::Display>(value: T) -> Painted<T> {
    Style::PLAIN.bold().paint(value)
}

pub fn path<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(CODE_FN).paint(value)
}

pub fn command<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(ACCENT).paint(value)
}

pub fn value<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(CODE_STR).paint(value)
}

pub fn name<T: fmt::Display>(value: T) -> Painted<T> {
    Style::fg(CODE_TYPE).paint(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_respect_color_level() {
        let style = Style::fg(OK).bold();
        assert_eq!(sgr(&style, ColorLevel::None, false), "");
        assert_eq!(sgr(&style, ColorLevel::Ansi16, false), "\x1b[1;92m");
        assert_eq!(
            sgr(&style, ColorLevel::TrueColor, false),
            "\x1b[1;38;2;123;216;143m"
        );
        assert_eq!(
            sgr(&style, ColorLevel::TrueColor, true),
            "\x1b[1;38;2;43;138;62m",
            "the light background's colour"
        );
        assert!(sgr(&style, ColorLevel::Ansi256, false).starts_with("\x1b[1;38;5;"));
        assert_eq!(sgr(&Style::PLAIN, ColorLevel::TrueColor, false), "");
    }

    #[test]
    fn palette_256_uses_nearest_color() {
        assert_eq!(ansi256(Rgb(0, 0, 0)), 16);
        assert_eq!(ansi256(Rgb(255, 255, 255)), 231);
        assert_eq!(ansi256(Rgb(128, 128, 128)), 244, "a grey takes the ramp");
        assert_eq!(ansi256(Rgb(255, 0, 0)), 196);
    }
}
