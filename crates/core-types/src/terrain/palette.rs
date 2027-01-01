use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{FIRST_LAYER, LAYER_LIMIT, TerrainMaterial};

pub const MOST_RUGGED: f32 = 3.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PaletteEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<TerrainMaterial>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruggedness: Option<f32>,
}

impl PaletteEntry {
    fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialRule {
    pub material: TerrainMaterial,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub over: Vec<TerrainMaterial>,
    #[serde(with = "range", skip_serializing_if = "Option::is_none")]
    pub slope: Option<[f32; 2]>,
    #[serde(with = "range", skip_serializing_if = "Option::is_none")]
    pub height: Option<[f32; 2]>,
    #[serde(with = "range", skip_serializing_if = "Option::is_none")]
    pub flow: Option<[f32; 2]>,
    #[serde(with = "range", skip_serializing_if = "Option::is_none")]
    pub sediment: Option<[f32; 2]>,
    pub softness: f32,
    pub breakup: f32,
}

mod range {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        range: &Option<[f32; 2]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        range
            .map(|ends| ends.map(|end| Some(end).filter(|end| end.is_finite())))
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<[f32; 2]>, D::Error> {
        let ends = Option::<[Option<f32>; 2]>::deserialize(deserializer)?;
        Ok(ends.map(|[low, high]| {
            [
                low.unwrap_or(f32::NEG_INFINITY),
                high.unwrap_or(f32::INFINITY),
            ]
        }))
    }
}

impl Default for MaterialRule {
    fn default() -> Self {
        Self {
            material: TerrainMaterial::GROUND,
            over: Vec::new(),
            slope: None,
            height: None,
            flow: None,
            sediment: None,
            softness: 0.3,
            breakup: 0.4,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entries: BTreeMap<u8, PaletteEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<MaterialRule>,
}

impl Palette {
    pub fn is_plain(&self) -> bool {
        self.entries.is_empty() && self.rules.is_empty()
    }

    pub fn mend(&mut self) {
        let known = |material: TerrainMaterial| {
            material.is_solid() && TerrainMaterial::from_index(material.index()).is_some()
        };
        for entry in self.entries.values_mut() {
            entry.material = entry
                .material
                .filter(|material| known(*material) && material.layer().is_none());
        }
        self.rules.retain(|rule| known(rule.material));
    }

    fn entry(&self, material: TerrainMaterial) -> Option<&PaletteEntry> {
        self.entries.get(&material.index())
    }

    pub fn change(&mut self, material: TerrainMaterial, change: impl FnOnce(&mut PaletteEntry)) {
        let entry = self.entries.entry(material.index()).or_default();
        change(entry);
        if entry.is_plain() {
            self.entries.remove(&material.index());
        }
    }

    /// The built-in material it is.
    pub fn base(&self, material: TerrainMaterial) -> TerrainMaterial {
        if material.layer().is_none() {
            return material;
        }
        self.entry(material)
            .and_then(|entry| entry.material)
            .unwrap_or(TerrainMaterial::GROUND)
    }

    pub fn wire(&self, material: TerrainMaterial) -> u8 {
        self.base(material).wire().expect("a built-in material")
    }

    pub fn color(&self, material: TerrainMaterial) -> [f32; 3] {
        self.entry(material)
            .and_then(|entry| entry.color)
            .unwrap_or_else(|| self.base(material).default_color())
    }

    pub fn variant(&self, material: TerrainMaterial) -> Option<&str> {
        self.entry(material)?.variant.as_deref()
    }

    pub fn ruggedness(&self, material: TerrainMaterial) -> f32 {
        self.entry(material)
            .and_then(|entry| entry.ruggedness)
            .unwrap_or_else(|| self.base(material).default_ruggedness())
            .clamp(0.0, MOST_RUGGED)
    }

    pub fn most_rugged(&self) -> f32 {
        TerrainMaterial::built_in()
            .chain(self.layers().map(|(layer, _)| layer))
            .map(|material| self.ruggedness(material))
            .fold(0.0, f32::max)
    }

    pub fn name(&self, material: TerrainMaterial) -> &str {
        self.entry(material)
            .and_then(|entry| entry.name.as_deref())
            .unwrap_or_else(|| material.name())
    }

    pub fn layers(&self) -> impl Iterator<Item = (TerrainMaterial, &PaletteEntry)> {
        self.entries
            .range(FIRST_LAYER..)
            .filter_map(|(index, entry)| Some((TerrainMaterial::from_index(*index)?, entry)))
    }

    pub fn find(&self, name: &str) -> Option<TerrainMaterial> {
        self.layers()
            .find(|(_, entry)| entry.name.as_deref() == Some(name))
            .map(|(layer, _)| layer)
            .or_else(|| TerrainMaterial::from_name(name))
    }

    pub fn set_layer(&mut self, entry: PaletteEntry) -> Option<TerrainMaterial> {
        let known = self
            .layers()
            .find(|(_, known)| known.name == entry.name)
            .map(|(layer, _)| layer);
        let layer = known.or_else(|| {
            (0..LAYER_LIMIT as u8)
                .map(|at| FIRST_LAYER + at)
                .find(|index| !self.entries.contains_key(index))
                .and_then(TerrainMaterial::from_index)
        })?;
        self.entries.insert(layer.index(), entry);
        Some(layer)
    }

    pub fn remove_layer(&mut self, layer: TerrainMaterial) {
        let base = self.base(layer);
        self.entries.remove(&layer.index());
        self.rules.retain(|rule| rule.material != layer);
        let over = self.rules.iter_mut().flat_map(|rule| &mut rule.over);
        over.filter(|material| **material == layer)
            .for_each(|material| *material = base);
    }

    pub fn lays_like(&self, other: &Self) -> bool {
        let rugged = |palette: &Self| {
            let entries = palette.entries.iter();
            entries
                .filter(|(_, entry)| entry.ruggedness.is_some() || entry.material.is_some())
                .map(|(index, entry)| (*index, entry.ruggedness, entry.material))
                .collect::<Vec<_>>()
        };
        self.rules == other.rules && rugged(self) == rugged(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, material: TerrainMaterial) -> PaletteEntry {
        PaletteEntry {
            name: Some(name.to_owned()),
            material: Some(material),
            ..PaletteEntry::default()
        }
    }

    #[test]
    fn layer_defaults_to_base_material() {
        let mut palette = Palette::default();
        let wet = palette
            .set_layer(layer("Wet rock", TerrainMaterial::ROCK))
            .expect("room");
        assert_eq!(palette.find("Wet rock"), Some(wet));
        assert_eq!(palette.wire(wet), palette.wire(TerrainMaterial::ROCK));
        assert_eq!(palette.color(wet), TerrainMaterial::ROCK.default_color());

        palette.change(wet, |entry| entry.color = Some([0.1, 0.2, 0.3]));
        assert_eq!(palette.color(wet), [0.1, 0.2, 0.3]);
        assert_ne!(palette.color(TerrainMaterial::ROCK), [0.1, 0.2, 0.3]);
    }

    #[test]
    fn layer_update_preserves_byte() {
        let mut palette = Palette::default();
        let first = palette.set_layer(layer("A", TerrainMaterial::SAND));
        let second = palette.set_layer(layer("B", TerrainMaterial::SAND));
        assert_ne!(first, second);
        assert_eq!(palette.set_layer(layer("A", TerrainMaterial::MUD)), first);
        assert_eq!(palette.layers().count(), 2);
    }

    #[test]
    fn layer_removal_deletes_or_remaps_rules() {
        let mut palette = Palette::default();
        let wet = palette
            .set_layer(layer("Wet", TerrainMaterial::ROCK))
            .unwrap();
        let rule = |material, over: &[TerrainMaterial]| MaterialRule {
            material,
            over: over.to_vec(),
            ..MaterialRule::default()
        };
        let snow = TerrainMaterial::SNOW;
        palette.rules = vec![rule(wet, &[]), rule(snow, &[wet, TerrainMaterial::SAND])];
        palette.remove_layer(wet);
        assert_eq!(palette.find("Wet"), None);
        assert_eq!(
            palette.rules,
            [rule(snow, &[TerrainMaterial::ROCK, TerrainMaterial::SAND])]
        );
    }

    #[test]
    fn open_ended_rule_survives_json() {
        let palette = Palette {
            rules: vec![MaterialRule {
                height: Some([90.0, f32::INFINITY]),
                slope: Some([f32::NEG_INFINITY, 20.0]),
                ..MaterialRule::default()
            }],
            ..Palette::default()
        };
        let text = serde_json::to_string(&palette).unwrap();
        assert_eq!(serde_json::from_str::<Palette>(&text).unwrap(), palette);
    }

    #[test]
    fn palette_repair_removes_unknown_materials() {
        let layer_byte = FIRST_LAYER;
        let text = format!(
            r#"{{"entries":{{"{layer_byte}":{{"name":"A","material":{layer_byte}}}}},
                "rules":[{{"material":120}},{{"material":0}},{{"material":{}}}]}}"#,
            TerrainMaterial::ROCK.index(),
        );
        let mut palette: Palette = serde_json::from_str(&text).unwrap();
        palette.mend();
        let layer = palette.find("A").unwrap();
        assert_eq!(palette.wire(layer), palette.wire(TerrainMaterial::GROUND));
        let laid: Vec<_> = palette.rules.iter().map(|rule| rule.material).collect();
        assert_eq!(laid, [TerrainMaterial::ROCK]);
    }

    #[test]
    fn full_palette_rejects_new_layer() {
        let mut palette = Palette::default();
        for at in 0..LAYER_LIMIT {
            let name = at.to_string();
            assert!(
                palette
                    .set_layer(layer(&name, TerrainMaterial::MUD))
                    .is_some()
            );
        }
        assert_eq!(palette.set_layer(layer("more", TerrainMaterial::MUD)), None);
    }
}
