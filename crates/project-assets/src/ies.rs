#[derive(Clone, Debug, PartialEq)]
pub struct IesProfile {
    pub vertical: Vec<f32>,
    pub horizontal: Vec<f32>,
    pub candela: Vec<Vec<f32>>,
}

impl IesProfile {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut lines = text.lines();
        let tilt = lines
            .by_ref()
            .find(|line| line.trim_start().starts_with("TILT="))
            .ok_or_else(|| anyhow::anyhow!("not an IES profile: no TILT line"))?;
        anyhow::ensure!(
            tilt.trim() == "TILT=NONE",
            "IES tilt tables are not supported"
        );
        let mut numbers = lines
            .flat_map(|line| line.split(|c: char| c.is_whitespace() || c == ','))
            .filter(|token| !token.is_empty())
            .map(|token| {
                token
                    .parse::<f32>()
                    .map_err(|_| anyhow::anyhow!("{token:?} is not a number"))
            });
        let mut next = || -> anyhow::Result<f32> {
            numbers
                .next()
                .unwrap_or_else(|| Err(anyhow::anyhow!("the profile ends early")))
        };
        let _lamps = next()?;
        let _lumens = next()?;
        let multiplier = next()?;
        let vertical_count = next()? as usize;
        let horizontal_count = next()? as usize;
        let photometric_type = next()? as u32;
        for _ in 0..4 {
            next()?;
        }
        for _ in 0..3 {
            next()?;
        }
        anyhow::ensure!(
            (2..=1024).contains(&vertical_count) && (1..=1024).contains(&horizontal_count),
            "the profile's angle counts are out of range"
        );
        anyhow::ensure!(photometric_type == 1, "only type C photometry is supported");
        let vertical = (0..vertical_count)
            .map(|_| next())
            .collect::<anyhow::Result<Vec<_>>>()?;
        let horizontal = (0..horizontal_count)
            .map(|_| next())
            .collect::<anyhow::Result<Vec<_>>>()?;
        let candela = (0..horizontal_count)
            .map(|_| {
                (0..vertical_count)
                    .map(|_| next().map(|value| (value * multiplier).max(0.0)))
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            vertical,
            horizontal,
            candela,
        })
    }

    pub fn candela_at(&self, vertical: f32, horizontal: f32) -> f32 {
        let last = *self.horizontal.last().unwrap_or(&0.0);
        let mut h = horizontal.rem_euclid(360.0);
        if self.horizontal.len() == 1 {
            h = self.horizontal[0];
        } else if last <= 90.0 + 1e-3 {
            h %= 180.0;
            if h > 90.0 {
                h = 180.0 - h;
            }
        } else if last <= 180.0 + 1e-3 && h > 180.0 {
            h = 360.0 - h;
        }
        let (h0, h1, ht) = bracket(&self.horizontal, h);
        let (v0, v1, vt) = bracket(&self.vertical, vertical);
        let row = |index: usize| {
            let values = &self.candela[index];
            values[v0] + (values[v1] - values[v0]) * vt
        };
        row(h0) + (row(h1) - row(h0)) * ht
    }

    pub fn rasterise(&self, size: u32) -> image::RgbaImage {
        let peak = self
            .candela
            .iter()
            .flatten()
            .fold(0.0_f32, |peak, value| peak.max(*value))
            .max(1e-6);
        image::RgbaImage::from_fn(size, size, |x, y| {
            let horizontal = (x as f32 + 0.5) / size as f32 * 360.0;
            let vertical = (y as f32 + 0.5) / size as f32 * 180.0;
            let value = (self.candela_at(vertical, horizontal) / peak).clamp(0.0, 1.0);
            let encoded = if value <= 0.003_130_8 {
                value * 12.92
            } else {
                1.055 * value.powf(1.0 / 2.4) - 0.055
            };
            let byte = (encoded * 255.0).round() as u8;
            image::Rgba([byte, byte, byte, 255])
        })
    }
}

fn bracket(table: &[f32], value: f32) -> (usize, usize, f32) {
    if table.len() < 2 || value <= table[0] {
        return (0, 0, 0.0);
    }
    for index in 1..table.len() {
        if value <= table[index] {
            let span = (table[index] - table[index - 1]).max(1e-6);
            return (index - 1, index, (value - table[index - 1]) / span);
        }
    }
    let last = table.len() - 1;
    (last, last, 0.0)
}

pub fn builtin_cookie(source: &str) -> Option<&'static [u8]> {
    use crate::assets::textures::lighting;
    match source.trim().strip_prefix("astasset://cookies/")? {
        "window" => Some(lighting::COOKIE_WINDOW),
        "blinds" => Some(lighting::COOKIE_BLINDS),
        "leaves" => Some(lighting::COOKIE_LEAVES),
        _ => None,
    }
}

pub fn builtin_ies(source: &str) -> Option<&'static [u8]> {
    use crate::assets::textures::lighting;
    match source.trim().strip_prefix("astasset://ies/")? {
        "downlight" => Some(lighting::IES_DOWNLIGHT),
        "spot-narrow" => Some(lighting::IES_SPOT_NARROW),
        "bollard" => Some(lighting::IES_BOLLARD),
        "sconce" => Some(lighting::IES_SCONCE),
        "wall-wash" => Some(lighting::IES_WALL_WASH),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_ies_profiles_parse_and_peak() {
        for name in ["downlight", "spot-narrow", "bollard", "sconce", "wall-wash"] {
            let bytes = builtin_ies(&format!("astasset://ies/{name}")).expect("bundled");
            let profile = IesProfile::parse(std::str::from_utf8(bytes).unwrap())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let image = profile.rasterise(64);
            assert!(
                image.pixels().any(|pixel| pixel[0] >= 240),
                "{name} has a peak"
            );
        }
    }

    #[test]
    fn downlight_ies_peaks_downward() {
        let bytes = builtin_ies("astasset://ies/downlight").unwrap();
        let profile = IesProfile::parse(std::str::from_utf8(bytes).unwrap()).unwrap();
        assert!(profile.candela_at(0.0, 0.0) > profile.candela_at(45.0, 0.0));
        assert_eq!(profile.candela_at(120.0, 200.0), 0.0);
        assert_eq!(
            profile.candela_at(30.0, 10.0),
            profile.candela_at(30.0, 250.0)
        );
    }

    #[test]
    fn ies_quadrant_symmetry_mirrors() {
        let profile = IesProfile {
            vertical: vec![0.0, 90.0],
            horizontal: vec![0.0, 90.0],
            candela: vec![vec![10.0, 0.0], vec![20.0, 0.0]],
        };
        assert_eq!(profile.candela_at(0.0, 90.0), 20.0);
        assert_eq!(profile.candela_at(0.0, 270.0), 20.0);
        assert_eq!(profile.candela_at(0.0, 180.0), 10.0);
    }

    #[test]
    fn invalid_ies_profile_rejected() {
        assert!(IesProfile::parse("IESNA:LM-63-2002\nTILT=INCLUDE\n1 2 3").is_err());
        assert!(IesProfile::parse("IESNA:LM-63-2002\nTILT=NONE\n1 -1 1 37").is_err());
        assert!(IesProfile::parse("no tilt line at all").is_err());
    }
}
