mod material;

pub use asterune_geometry::bake_maps::{
    BakeMesh, BakedMaps, MapKind, MapSettings, Progress, bake_maps, bake_maps_with,
};
pub use material::{
    BakedMaterial, MaterialMap, MaterialSettings, MaterialSource, PictureMaps, Script, SourceMaps,
    bake_material, to_linear, to_srgb,
};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Job {
    #[serde(rename_all = "camelCase")]
    Maps {
        low: String,
        high: String,
        maps: Vec<MapKind>,
        distance: f32,
        samples: u32,
        occlusion_distance: f32,
    },
    #[serde(rename_all = "camelCase")]
    Material {
        target: String,
        maps: Vec<MaterialMap>,
    },
}

impl Job {
    pub fn outputs(&self) -> Vec<&'static str> {
        match self {
            Job::Maps { maps, .. } => maps.iter().map(|map| map.name()).collect(),
            Job::Material { maps, .. } => maps.iter().map(|map| map.name()).collect(),
        }
    }

    pub fn sources(&self) -> Vec<&str> {
        match self {
            Job::Maps { low, high, .. } => vec![low, high],
            Job::Material { target, .. } => vec![target],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub map: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bake {
    pub version: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(flatten)]
    pub job: Job,
    pub width: u32,
    pub height: u32,
    pub padding: u32,
    #[serde(default)]
    pub apply: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub far_level: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Output>,
    #[serde(default)]
    pub made_from: u64,
}

fn is_zero(level: &u8) -> bool {
    *level == 0
}

impl Bake {
    pub fn maps(low: &str, high: &str) -> Self {
        let settings = MapSettings::default();
        Self {
            version: VERSION,
            place: String::new(),
            job: Job::Maps {
                low: low.to_owned(),
                high: high.to_owned(),
                maps: settings.maps,
                distance: settings.distance,
                samples: settings.samples,
                occlusion_distance: settings.occlusion_distance,
            },
            width: settings.width,
            height: settings.height,
            padding: settings.padding,
            apply: true,
            far_level: 0,
            outputs: Vec::new(),
            made_from: 0,
        }
    }

    pub fn material(target: &str) -> Self {
        let settings = MaterialSettings::default();
        Self {
            version: VERSION,
            place: String::new(),
            job: Job::Material {
                target: target.to_owned(),
                maps: settings.maps,
            },
            width: settings.width,
            height: settings.height,
            padding: settings.padding,
            apply: false,
            far_level: 0,
            outputs: Vec::new(),
            made_from: 0,
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let bake: Bake =
            serde_json::from_slice(bytes).map_err(|error| format!("not a bake: {error}"))?;
        bake.check()?;
        Ok(bake)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut text = serde_json::to_vec_pretty(self).expect("a bake serialises");
        text.push(b'\n');
        text
    }

    pub fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("bake version {} is not {VERSION}", self.version));
        }
        if !(16..=8192).contains(&self.width) || !(16..=8192).contains(&self.height) {
            return Err("a bake is 16 to 8192 pixels a side".into());
        }
        if self.padding > 64 {
            return Err("padding is at most 64 pixels".into());
        }
        match &self.job {
            Job::Maps {
                maps,
                distance,
                samples,
                occlusion_distance,
                ..
            } => {
                if maps.is_empty() {
                    return Err("a map bake makes at least one map".into());
                }
                if !(distance.is_finite() && *distance > 0.0)
                    || !(occlusion_distance.is_finite() && *occlusion_distance > 0.0)
                {
                    return Err("distances are positive".into());
                }
                if !(1..=1024).contains(samples) {
                    return Err("samples are 1 to 1024".into());
                }
            }
            Job::Material { maps, .. } => {
                if maps.is_empty() {
                    return Err("a material bake makes at least one map".into());
                }
            }
        }
        Ok(())
    }

    pub fn map_settings(&self) -> Option<MapSettings> {
        match &self.job {
            Job::Maps {
                maps,
                distance,
                samples,
                occlusion_distance,
                ..
            } => Some(MapSettings {
                width: self.width,
                height: self.height,
                maps: maps.clone(),
                distance: *distance,
                samples: *samples,
                occlusion_distance: *occlusion_distance,
                padding: self.padding,
            }),
            Job::Material { .. } => None,
        }
    }

    pub fn material_settings(&self) -> Option<MaterialSettings> {
        match &self.job {
            Job::Material { maps, .. } => Some(MaterialSettings {
                width: self.width,
                height: self.height,
                padding: self.padding,
                maps: maps.clone(),
            }),
            Job::Maps { .. } => None,
        }
    }

    pub fn output_path(name: &str, map: &str) -> String {
        format!("Images/Bakes/{name}/{name}_{map}.png")
    }
}

#[derive(Clone, Debug)]
pub struct Stamp(u64);

impl Default for Stamp {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Stamp {
    pub fn add(&mut self, bytes: &[u8]) -> &mut Self {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }

    pub fn add_floats(&mut self, values: impl IntoIterator<Item = f32>) -> &mut Self {
        for value in values {
            self.add(&value.to_bits().to_le_bytes());
        }
        self
    }

    pub fn finish(&self) -> u64 {
        self.0.max(1)
    }
}

pub fn png(width: u32, height: u32, texels: &[[f32; 4]]) -> Result<Vec<u8>, String> {
    let rgba: Vec<u8> = texels
        .iter()
        .flat_map(|texel| texel.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect();
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or("the texels do not fill the picture")?;
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_round_trip_rejects_invalid_data() {
        let mut bake = Bake::maps("World/Low", "World/High");
        bake.outputs.push(Output {
            map: "Normal".into(),
            file: "asset://Images/Bakes/Rock/Rock_Normal.png".into(),
        });
        bake.made_from = 42;
        let back = Bake::parse(&bake.to_bytes()).unwrap();
        assert_eq!(back, bake);
        let text = String::from_utf8(bake.to_bytes()).unwrap();
        assert!(
            text.contains("\"kind\": \"maps\"") && text.contains("\"occlusionDistance\""),
            "{text}"
        );
        let mut wide = bake.clone();
        wide.width = 9000;
        assert!(Bake::parse(&wide.to_bytes()).is_err());
        assert!(Bake::parse(b"{\"version\": 1}").is_err());
    }

    #[test]
    fn stamps_change_with_any_byte() {
        let one = Stamp::default()
            .add(b"mesh")
            .add_floats([1.0, 2.0])
            .finish();
        let same = Stamp::default()
            .add(b"mesh")
            .add_floats([1.0, 2.0])
            .finish();
        let moved = Stamp::default()
            .add(b"mesh")
            .add_floats([1.0, 2.5])
            .finish();
        assert_eq!(one, same);
        assert_ne!(one, moved);
    }

    #[test]
    fn png_preserves_texels() {
        let bytes = png(2, 1, &[[1.0, 0.0, 0.0, 1.0], [0.0, 0.5, 1.0, 1.0]]).unwrap();
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [0, 128, 255, 255]);
    }
}
