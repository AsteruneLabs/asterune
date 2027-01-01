mod format;
mod half;
mod inputs;
mod lightmaps;
mod octahedral;
mod sample;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use crate::instance::InstanceId;
use crate::instance::object::{ComponentKind, ObjectComponent};

pub use format::{
    BakeError, BakeKind, LightmapBake, LightmapVertex, LightmappedObject, MAX_LIGHTMAP_PAGE,
    ProbeGridBake, ReflectionBake, ScenarioLayer, decode, encode_grid, encode_lightmaps,
    encode_reflection, peek,
};
pub use half::{f16_bits, f16_value, rgb9e5, rgb9e5_value};
pub use inputs::{BakeInputs, InputsHasher};
pub use lightmaps::{lightmap_inputs, lightmap_scale, object_source};
pub use octahedral::{
    IRRADIANCE_INTERIOR, IRRADIANCE_TILE, VISIBILITY_INTERIOR, VISIBILITY_TILE, border_source,
    oct_decode, oct_encode, texel_direction,
};
pub use sample::{GridFrame, IndirectSample};

pub const EXTENSION: &str = "astbake";

pub const MAX_AXIS_PROBES: u32 = 64;

pub const MAX_VOLUME_PROBES: u32 = 32_768;

pub fn grid_resolution(size: [f32; 3], spacing: f32) -> [u32; 3] {
    let spacing = spacing.max(0.5);
    let mut resolution = size
        .map(|extent| ((extent.max(0.0) / spacing).round() as u32 + 1).clamp(2, MAX_AXIS_PROBES));
    while resolution.iter().product::<u32>() > MAX_VOLUME_PROBES {
        resolution = resolution.map(|axis| (axis * 7 / 8).max(2));
    }
    resolution
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BakeQuality {
    Preview,
    #[default]
    Production,
}

impl BakeQuality {
    pub fn from_wire(value: u8) -> Self {
        if value == 0 {
            Self::Preview
        } else {
            Self::Production
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Self::Preview => 0,
            Self::Production => 1,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "preview" => Some(Self::Preview),
            "production" => Some(Self::Production),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Production => "Production",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScenarioWeights(Vec<(String, f32)>);

impl ScenarioWeights {
    pub fn new(weights: impl IntoIterator<Item = (String, f32)>) -> Self {
        let mut merged: Vec<(String, f32)> = Vec::new();
        for (name, weight) in weights {
            let weight = if weight.is_finite() {
                weight.max(0.0)
            } else {
                0.0
            };
            match merged.iter_mut().find(|(known, _)| *known == name) {
                Some((_, known)) => *known = known.max(weight),
                None => merged.push((name, weight)),
            }
        }
        merged.sort_by(|a, b| a.0.cmp(&b.0));
        Self(merged)
    }

    pub fn get(&self, name: &str) -> f32 {
        self.0
            .binary_search_by(|(known, _)| known.as_str().cmp(name))
            .map_or(0.0, |at| self.0[at].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, f32)> {
        self.0.iter().map(|(name, weight)| (name.as_str(), *weight))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl ProbeGridBake {
    pub fn composed_irradiance(
        &self,
        weights: &ScenarioWeights,
    ) -> std::borrow::Cow<'_, [[u16; 4]]> {
        let shown: Vec<(&[[u16; 4]], f32)> = self
            .scenarios
            .iter()
            .map(|layer| (layer.data.as_slice(), weights.get(&layer.scenario)))
            .filter(|(_, weight)| *weight != 0.0)
            .collect();
        if shown.is_empty() {
            return std::borrow::Cow::Borrowed(&self.irradiance);
        }
        let composed = self
            .irradiance
            .iter()
            .enumerate()
            .map(|(index, texel)| {
                let base = texel.map(f16_value);
                let mut light = [base[0], base[1], base[2]];
                for (layer, weight) in &shown {
                    let lit = layer[index];
                    for channel in 0..3 {
                        light[channel] += weight * (f16_value(lit[channel]) - base[channel]);
                    }
                }
                [
                    f16_bits(light[0].max(0.0)),
                    f16_bits(light[1].max(0.0)),
                    f16_bits(light[2].max(0.0)),
                    texel[3],
                ]
            })
            .collect();
        std::borrow::Cow::Owned(composed)
    }
}

impl ReflectionBake {
    pub fn composed_mips(&self, weights: &ScenarioWeights) -> Vec<Vec<[f32; 3]>> {
        let shown: Vec<(&Vec<Vec<u32>>, f32)> = self
            .scenarios
            .iter()
            .map(|layer| (&layer.data, weights.get(&layer.scenario)))
            .filter(|(_, weight)| *weight != 0.0)
            .collect();
        self.mips
            .iter()
            .enumerate()
            .map(|(level, mip)| {
                mip.iter()
                    .enumerate()
                    .map(|(index, texel)| {
                        let base = rgb9e5_value(*texel);
                        let mut light = base;
                        for (layer, weight) in &shown {
                            let lit = rgb9e5_value(layer[level][index]);
                            for channel in 0..3 {
                                light[channel] += weight * (lit[channel] - base[channel]);
                            }
                        }
                        light.map(|value| value.max(0.0))
                    })
                    .collect()
            })
            .collect()
    }
}

impl ProbeGridOrCube {
    pub fn scenario_names(&self) -> Vec<&str> {
        match self {
            Self::Grid(grid) => grid
                .scenarios
                .iter()
                .map(|layer| layer.scenario.as_str())
                .collect(),
            Self::Cube(cube) => cube
                .scenarios
                .iter()
                .map(|layer| layer.scenario.as_str())
                .collect(),
            Self::Lightmaps(_) => Vec::new(),
        }
    }
}

pub type BakeOwner = (InstanceId, ComponentKind);

pub fn object_bakes(object: &ObjectComponent) -> impl Iterator<Item = (ComponentKind, &str)> {
    let volume = object.light_probe_volume().map(|volume| {
        (
            ComponentKind::LightProbeVolume,
            volume.baked_lighting.as_str(),
        )
    });
    let probe = object.reflection_probe().map(|probe| {
        (
            ComponentKind::ReflectionProbe,
            probe.baked_lighting.as_str(),
        )
    });
    volume.into_iter().chain(probe)
}

pub fn set_object_bake(object: &mut ObjectComponent, kind: ComponentKind, file: String) -> bool {
    let slot = match kind {
        ComponentKind::LightProbeVolume => object
            .light_probe_volume_mut()
            .map(|volume| &mut volume.baked_lighting),
        ComponentKind::ReflectionProbe => object
            .reflection_probe_mut()
            .map(|probe| &mut probe.baked_lighting),
        _ => None,
    };
    let Some(slot) = slot else {
        return false;
    };
    *slot = file;
    true
}

pub const BAKE_STATE_NOT_BAKED: u8 = 0;
pub const BAKE_STATE_BAKING: u8 = 1;
pub const BAKE_STATE_BAKED: u8 = 2;
pub const BAKE_STATE_STALE: u8 = 3;

fn store() -> &'static RwLock<HashMap<String, Option<Arc<ProbeGridOrCube>>>> {
    static STORE: OnceLock<RwLock<HashMap<String, Option<Arc<ProbeGridOrCube>>>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProbeGridOrCube {
    Grid(ProbeGridBake),
    Cube(ReflectionBake),
    Lightmaps(LightmapBake),
}

impl ProbeGridOrCube {
    pub fn inputs(&self) -> u64 {
        match self {
            Self::Grid(grid) => grid.inputs,
            Self::Cube(cube) => cube.inputs,
            Self::Lightmaps(lightmaps) => lightmaps.inputs,
        }
    }

    pub fn component(&self) -> ComponentKind {
        match self {
            Self::Grid(_) => ComponentKind::LightProbeVolume,
            Self::Cube(_) => ComponentKind::ReflectionProbe,
            Self::Lightmaps(_) => ComponentKind::Lightmaps,
        }
    }

    pub fn as_grid(&self) -> Option<&ProbeGridBake> {
        match self {
            Self::Grid(grid) => Some(grid),
            _ => None,
        }
    }

    pub fn as_cube(&self) -> Option<&ReflectionBake> {
        match self {
            Self::Cube(cube) => Some(cube),
            _ => None,
        }
    }

    pub fn as_lightmaps(&self) -> Option<&LightmapBake> {
        match self {
            Self::Lightmaps(lightmaps) => Some(lightmaps),
            _ => None,
        }
    }

    pub fn bytes(&self) -> usize {
        match self {
            Self::Grid(grid) => grid.bytes(),
            Self::Cube(cube) => cube.bytes(),
            Self::Lightmaps(lightmaps) => lightmaps.bytes(),
        }
    }
}

pub fn load(content_id: &str) -> Option<Arc<ProbeGridOrCube>> {
    let content_id = content_id.trim();
    if content_id.is_empty() {
        return None;
    }
    if let Some(found) = store()
        .read()
        .ok()
        .and_then(|store| store.get(content_id).cloned())
    {
        return found;
    }
    let loaded = crate::assets::read_content(content_id, crate::assets::AssetKind::BakedLighting)
        .map_err(|error| error.to_string())
        .and_then(|bytes| decode(&bytes).map_err(|error| error.to_string()));
    let value = match loaded {
        Ok(bake) => Some(Arc::new(bake)),
        Err(error) => {
            tracing::warn!("Cannot read baked lighting {content_id}: {error}");
            None
        }
    };
    if let Ok(mut store) = store().write() {
        store.insert(content_id.to_owned(), value.clone());
    }
    value
}

pub fn remember(content_id: &str, bake: Arc<ProbeGridOrCube>) {
    if let Ok(mut store) = store().write() {
        store.insert(content_id.trim().to_owned(), Some(bake));
    }
}

pub fn forget_all() {
    if let Ok(mut store) = store().write() {
        store.clear();
    }
}

pub fn content_id_for(place: &str, bytes: &[u8]) -> String {
    let digest = crate::assets::sha256_hex(bytes);
    format!(
        "{}{}/{}/{}.{EXTENSION}",
        crate::assets::SCHEME,
        crate::assets::AssetKind::BakedLighting.directory(),
        place_folder(place),
        &digest[..16]
    )
}

pub fn place_folder(place: &str) -> String {
    let name = crate::assets::sanitize_name(place);
    if name.is_empty() {
        "Place".to_owned()
    } else {
        name
    }
}
