use crate::assets::textures::display::{TEAL_ORANGE, WARM_FILM};
use crate::decode_image;

#[derive(Clone, Debug, PartialEq)]
pub struct ColorLut {
    pub size: u32,
    pub entries: Vec<[f32; 3]>,
}

impl ColorLut {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut size = None;
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let first = words.next().unwrap_or_default();
            match first {
                "TITLE" => continue,
                "LUT_3D_SIZE" => {
                    let value: u32 = words
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("LUT_3D_SIZE has no value"))?
                        .parse()?;
                    anyhow::ensure!(
                        (2..=128).contains(&value),
                        "LUT_3D_SIZE {value} is out of range"
                    );
                    size = Some(value);
                }
                "LUT_1D_SIZE" => anyhow::bail!("a 1D table is not a grade this effect applies"),
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let values: Vec<f32> = words.map(str::parse).collect::<Result<_, _>>()?;
                    let expected = if first == "DOMAIN_MIN" { 0.0 } else { 1.0 };
                    anyhow::ensure!(
                        values.iter().all(|value| (value - expected).abs() < 1e-4),
                        "{first} must be {expected} on every channel"
                    );
                }
                _ => {
                    let red: f32 = first.parse()?;
                    let rest: Vec<f32> = words.map(str::parse).collect::<Result<_, _>>()?;
                    anyhow::ensure!(rest.len() == 2, "a table line is three numbers: {line}");
                    entries.push([red, rest[0], rest[1]]);
                }
            }
        }
        let size = size.ok_or_else(|| anyhow::anyhow!("no LUT_3D_SIZE"))?;
        anyhow::ensure!(
            entries.len() == (size * size * size) as usize,
            "LUT_3D_SIZE {size} wants {} lines, the file has {}",
            size * size * size,
            entries.len()
        );
        Ok(Self { size, entries })
    }

    pub fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let picture = bytes.starts_with(b"\x89PNG")
            || bytes.starts_with(&[0xff, 0xd8, 0xff])
            || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
        if picture {
            let image = decode_image(bytes)?;
            return Self::from_strip(&image.to_rgba8());
        }
        Self::parse(std::str::from_utf8(bytes)?)
    }

    pub fn from_strip(image: &image::RgbaImage) -> anyhow::Result<Self> {
        let (width, height) = image.dimensions();
        anyhow::ensure!(
            (2..=128).contains(&height) && width == height * height,
            "a lookup strip is N squares of N pixels side by side (256x16, 1024x32 or \
             4096x64); this picture is {width}x{height}"
        );
        let size = height;
        let row_green = |y: u32| -> f32 {
            (0..width)
                .map(|x| f32::from(image.get_pixel(x, y)[1]))
                .sum::<f32>()
        };
        let upward = row_green(0) > row_green(size - 1);
        let mut entries = Vec::with_capacity((size * size * size) as usize);
        for blue in 0..size {
            for green in 0..size {
                let y = if upward { size - 1 - green } else { green };
                for red in 0..size {
                    let pixel = image.get_pixel(blue * size + red, y);
                    entries.push([0, 1, 2].map(|channel| f32::from(pixel[channel]) / 255.0));
                }
            }
        }
        Ok(Self { size, entries })
    }

    pub fn identity() -> Self {
        let size: u32 = 2;
        let entries = (0..size * size * size)
            .map(|index| {
                let axis =
                    |shift: u32| ((index / size.pow(shift)) % size) as f32 / (size - 1) as f32;
                [axis(0), axis(1), axis(2)]
            })
            .collect();
        Self { size, entries }
    }
}

pub fn builtin_lut(source: &str) -> Option<&'static [u8]> {
    match source.trim().strip_prefix("astasset://luts/")? {
        "warm-film" => Some(WARM_FILM),
        "teal-orange" => Some(TEAL_ORANGE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neutral_strip(size: u32, upward: bool) -> image::RgbaImage {
        let level = |step: u32| (step * 255 / (size - 1)) as u8;
        image::RgbaImage::from_fn(size * size, size, |x, y| {
            let green = if upward { size - 1 - y } else { y };
            image::Rgba([level(x % size), level(green), level(x / size), 255])
        })
    }

    #[test]
    fn identity_lut_accepts_both_strip_orientations() {
        for upward in [false, true] {
            let lut = ColorLut::from_strip(&neutral_strip(16, upward)).unwrap();
            assert_eq!(lut.size, 16);
            for (index, entry) in lut.entries.iter().enumerate() {
                let index = index as u32;
                let want = [index % 16, (index / 16) % 16, index / 256]
                    .map(|step| (step * 255 / 15) as f32 / 255.0);
                assert_eq!(*entry, want, "entry {index}, upward {upward}");
            }
        }
    }

    #[test]
    fn png_strip_decodes_like_cube() {
        let mut png = Vec::new();
        neutral_strip(4, false)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let lut = ColorLut::decode(&png).unwrap();
        assert_eq!(lut.size, 4);
        assert!(
            ColorLut::decode(
                b"LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n"
            )
            .is_ok()
        );
        let wrong = image::RgbaImage::new(30, 10);
        assert!(ColorLut::from_strip(&wrong).is_err());
    }

    #[test]
    fn cube_lut_parse() {
        let text = "TITLE \"t\"\nLUT_3D_SIZE 2\n# comment\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut = ColorLut::parse(text).unwrap();
        assert_eq!(lut, ColorLut::identity());
        assert!(ColorLut::parse("LUT_3D_SIZE 2\n0 0 0\n").is_err(), "short");
        assert!(ColorLut::parse("LUT_1D_SIZE 4\n").is_err(), "1D");
        assert!(
            ColorLut::parse("LUT_3D_SIZE 2\nDOMAIN_MAX 2 2 2\n").is_err(),
            "domain"
        );
    }

    #[test]
    fn bundled_luts_parse() {
        for name in ["warm-film", "teal-orange"] {
            let bytes = builtin_lut(&format!("astasset://luts/{name}")).unwrap();
            let lut = ColorLut::parse(std::str::from_utf8(bytes).unwrap()).unwrap();
            assert_eq!(lut.size, 17);
        }
    }
}
