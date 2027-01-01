use glam::Vec3;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Biome {
    Water,
    Plains,
    Dunes,
    Mountains,
    Arctic,
    Marsh,
    Hills,
    Canyons,
    Lavascape,
}

impl Biome {
    pub const ALL: [Self; 9] = [
        Self::Water,
        Self::Plains,
        Self::Dunes,
        Self::Mountains,
        Self::Arctic,
        Self::Marsh,
        Self::Hills,
        Self::Canyons,
        Self::Lavascape,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Water => "Water",
            Self::Plains => "Plains",
            Self::Dunes => "Dunes",
            Self::Mountains => "Mountains",
            Self::Arctic => "Arctic",
            Self::Marsh => "Marsh",
            Self::Hills => "Hills",
            Self::Canyons => "Canyons",
            Self::Lavascape => "Lavascape",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|biome| biome.name().eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenerateOptions {
    pub min: Vec3,
    pub max: Vec3,
    pub seed: u32,
    pub biomes: Vec<Biome>,
    pub biome_size: f32,
    pub amplitude: f32,
    pub caves: bool,
    pub erosion: f32,
    pub sea_level: f32,
}

impl Default for GenerateOptions {
    fn default() -> Self {
        Self {
            min: Vec3::new(-128.0, -16.0, -128.0),
            max: Vec3::new(128.0, 48.0, 128.0),
            seed: 1,
            biomes: vec![Biome::Plains, Biome::Hills, Biome::Mountains, Biome::Water],
            biome_size: 107.52,
            amplitude: 1.0,
            caves: false,
            erosion: 0.7,
            sea_level: 0.3,
        }
    }
}

impl GenerateOptions {
    #[doc(hidden)]
    pub fn height(&self) -> f32 {
        (self.max.y - self.min.y).max(4.0)
    }

    #[doc(hidden)]
    pub fn sea(&self) -> f32 {
        self.min.y + self.height() * self.sea_level.clamp(0.0, 0.95)
    }
}
