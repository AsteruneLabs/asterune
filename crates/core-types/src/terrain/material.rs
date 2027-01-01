use serde::{Deserialize, Serialize};

use crate::enums::{MATERIALS, MaterialCategory, material_category, material_id};

#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct TerrainMaterial(u8);

pub const FIRST_LAYER: u8 = 128;
pub const LAYER_LIMIT: usize = (super::tiles::KEEP_MATERIAL - FIRST_LAYER) as usize;

macro_rules! natural {
    ($($constant:ident: $name:literal, $tint:expr, $swatch:expr;)*) => {
        impl TerrainMaterial {
            $(pub const $constant: Self = Self::named($name);)*

            pub const NATURAL: &'static [Self] = &[$(Self::$constant),*];
        }

        const LOOKS: &[(TerrainMaterial, [f32; 3], [f32; 3])] =
            &[$((TerrainMaterial::$constant, $tint, $swatch)),*];
    };
}

natural! {
    GRASS: "Grass", [0.42, 0.55, 0.27], [0.36, 0.52, 0.24];
    MOSS: "Moss", [0.55, 0.70, 0.40], [0.33, 0.45, 0.20];
    FOLIAGE: "Foliage", [0.85, 0.78, 0.62], [0.55, 0.40, 0.22];
    GROUND: "Ground", [0.84, 0.80, 0.76], [0.45, 0.38, 0.28];
    MUD: "Mud", [0.50, 0.40, 0.32], [0.33, 0.26, 0.20];
    SAND: "Sand", [0.84, 0.76, 0.58], [0.82, 0.73, 0.54];
    GRAVEL: "Gravel", [0.80, 0.78, 0.74], [0.55, 0.53, 0.50];
    SANDSTONE: "Sandstone", [1.00, 0.86, 0.74], [0.72, 0.52, 0.40];
    ROCK: "Rock", [0.96, 0.93, 0.88], [0.45, 0.44, 0.42];
    SLATE: "Slate", [0.39, 0.42, 0.44], [0.35, 0.39, 0.41];
    BASALT: "Basalt", [0.80, 0.80, 0.84], [0.20, 0.20, 0.22];
    LIMESTONE: "Limestone", [0.96, 0.92, 0.86], [0.82, 0.76, 0.66];
    SNOW: "Snow", [1.00, 1.00, 1.00], [0.92, 0.94, 0.97];
    ICE: "Ice", [0.70, 0.86, 0.94], [0.66, 0.84, 0.93];
    LAVA: "Lava", [1.00, 0.86, 0.72], [0.85, 0.40, 0.14];
    ASPHALT: "Asphalt", [0.84, 0.86, 0.84], [0.26, 0.27, 0.27];
    PAVERS: "Pavers", [0.90, 0.90, 0.88], [0.60, 0.60, 0.57];
    CONCRETE: "Concrete", [0.62, 0.60, 0.56], [0.58, 0.56, 0.53];
    COBBLESTONE: "Cobblestone", [0.62, 0.58, 0.49], [0.49, 0.46, 0.39];
    BRICK: "Brick", [0.62, 0.38, 0.29], [0.60, 0.33, 0.25];
    WOOD_PLANKS: "WoodPlanks", [0.55, 0.43, 0.31], [0.55, 0.41, 0.27];
}

impl TerrainMaterial {
    pub const AIR: Self = Self(0);

    const fn named(name: &str) -> Self {
        let mut index = 0;
        while index < MATERIALS.len() {
            let (known, wanted) = (MATERIALS[index].0.as_bytes(), name.as_bytes());
            let mut at = 0;
            while at < known.len() && at < wanted.len() && known[at] == wanted[at] {
                at += 1;
            }
            if at == known.len() && at == wanted.len() {
                return Self(index as u8 + 1);
            }
            index += 1;
        }
        panic!("not a material");
    }

    pub fn built_in() -> impl Iterator<Item = Self> {
        (0..MATERIALS.len() as u8).filter_map(Self::from_wire)
    }

    pub fn from_index(index: u8) -> Option<Self> {
        let known = match index {
            0 => true,
            super::tiles::KEEP_MATERIAL => false,
            FIRST_LAYER.. => true,
            _ => Self::from_wire(index - 1).is_some(),
        };
        known.then_some(Self(index))
    }

    pub const fn index(self) -> u8 {
        self.0
    }

    pub fn from_wire(wire: u8) -> Option<Self> {
        let ground = usize::from(wire) < MATERIALS.len()
            && material_category(wire) != MaterialCategory::Special;
        ground.then_some(Self(wire + 1))
    }

    pub fn from_part_material(value: u32) -> Option<Self> {
        let wire = u8::try_from(value).ok()?;
        if material_id("Air") == Some(wire) {
            return Some(Self::AIR);
        }
        Self::from_wire(wire)
    }

    pub const fn default_ruggedness(self) -> f32 {
        match self {
            Self::ROCK => 0.9,
            Self::BASALT => 0.8,
            Self::SANDSTONE | Self::LIMESTONE => 0.7,
            Self::SLATE => 0.5,
            _ => 0.0,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        if name == "Air" {
            return Some(Self::AIR);
        }
        material_id(name).and_then(Self::from_wire)
    }

    pub fn layer(self) -> Option<u8> {
        (self.0 >= FIRST_LAYER).then(|| self.0 - FIRST_LAYER)
    }

    pub fn wire(self) -> Option<u8> {
        match self.0 {
            0 => material_id("Air"),
            FIRST_LAYER.. => None,
            index => Some(index - 1),
        }
    }

    pub fn name(self) -> &'static str {
        self.wire()
            .and_then(|wire| MATERIALS.get(usize::from(wire)))
            .map_or("Layer", |(name, _)| name)
    }

    pub const fn is_solid(self) -> bool {
        self.0 != 0
    }

    pub fn default_color(self) -> [f32; 3] {
        self.look().map_or([0.9; 3], |(tint, _)| tint)
    }

    pub fn swatch_color(self) -> Option<[f32; 3]> {
        self.look().map(|(_, swatch)| swatch)
    }

    fn look(self) -> Option<([f32; 3], [f32; 3])> {
        LOOKS
            .iter()
            .find(|(material, ..)| *material == self)
            .map(|(_, tint, swatch)| (*tint, *swatch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_material_name_survives_byte_round_trip() {
        let named: Vec<&str> = TerrainMaterial::built_in()
            .map(|material| {
                let read = TerrainMaterial::from_index(material.index()).expect("a material");
                assert_eq!(TerrainMaterial::from_name(read.name()), Some(material));
                read.name()
            })
            .collect();
        assert_eq!(named.len(), MATERIALS.len() - 2, "all but Water and Air");
        assert!(named.contains(&"Marble") && !named.contains(&"Water"));
    }

    #[test]
    fn layers_use_distinct_material_ids() {
        let layer = TerrainMaterial::from_index(FIRST_LAYER + 3).expect("a layer");
        assert_eq!((layer.layer(), layer.wire()), (Some(3), None));
        assert_eq!(TerrainMaterial::from_index(FIRST_LAYER - 1), None);
        assert_eq!(TerrainMaterial::from_index(u8::MAX), None);
    }
}
