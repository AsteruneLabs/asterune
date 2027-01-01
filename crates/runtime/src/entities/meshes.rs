use asterune_entities::glam::Vec3;
use rustc_hash::FxHashMap;

use crate::instance::object::Shape;

#[derive(Clone, Debug, PartialEq)]
pub enum MeshSource {
    Shape(Shape),
    Asset(String),
    Parts(Vec<MeshPart>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshPart {
    pub shape: Shape,
    pub size: Vec3,
    pub color: [f32; 3],
    pub offset: Vec3,
    pub rotation: asterune_entities::glam::Quat,
    pub sways: bool,
    pub geometry: Option<MeshGeometry>,
    pub material: Option<u8>,
    pub worn: Option<std::sync::Arc<WornSurface>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WornSurface {
    pub surface: crate::instance::SurfaceAppearanceComponent,
    pub color: [f32; 3],
    pub variant: Option<String>,
}

#[derive(Clone)]
pub struct MeshGeometry {
    pub baked: std::sync::Arc<crate::instance::BakedGeometry>,
    pub extent: Vec3,
}

impl MeshGeometry {
    pub fn scale_for(&self, size: Vec3) -> Vec3 {
        size / self.extent.max(Vec3::splat(1e-4))
    }
}

impl MeshPart {
    pub fn of_object(
        object: &crate::instance::object::ObjectComponent,
        offset: Vec3,
        rotation: asterune_entities::glam::Quat,
    ) -> Option<MeshPart> {
        use crate::instance::object::GeometrySource;
        let geometry = object.geometry.as_ref()?;
        let renderable = object.renderable.as_ref()?;
        let mut color = [
            renderable.color[0],
            renderable.color[1],
            renderable.color[2],
        ];
        let held = geometry.source.mesh();
        if held.is_some()
            && let Some(tint) = picture_tint(renderable.texture())
        {
            color = [color[0] * tint[0], color[1] * tint[1], color[2] * tint[2]];
        }
        let mut worn = None;
        if let Some(surface) = renderable.surface.as_deref() {
            if held.is_some() && surface.wears_pictures() {
                worn = Some(std::sync::Arc::new(WornSurface {
                    surface: surface.clone(),
                    color,
                    variant: renderable.material_variant.as_deref().map(str::to_owned),
                }));
            }
            let tint = picture_tint(&surface.color_map).unwrap_or([1.0; 3]);
            for channel in 0..3 {
                color[channel] *= surface.color[channel] * tint[channel];
            }
        }
        let shape = match &geometry.source {
            GeometrySource::Primitive(shape) => *shape,
            _ => Shape::Block,
        };
        Some(MeshPart {
            shape,
            size: geometry.size,
            color,
            offset,
            rotation,
            sways: false,
            geometry: held
                .filter(|mesh| !mesh.baked().is_empty())
                .map(|mesh| MeshGeometry {
                    baked: std::sync::Arc::clone(mesh.baked()),
                    extent: mesh.extent(),
                }),
            material: Some(renderable.material),
            worn,
        })
    }
}

impl std::fmt::Debug for MeshGeometry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "MeshGeometry({:016x}, {:?})",
            self.baked.key,
            self.extent.to_array().map(f32::to_bits)
        )
    }
}

impl PartialEq for MeshGeometry {
    fn eq(&self, other: &Self) -> bool {
        (std::sync::Arc::ptr_eq(&self.baked, &other.baked) || self.baked.key == other.baked.key)
            && self.extent == other.extent
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshAsset {
    pub source: MeshSource,
    pub size: Vec3,
    pub color: [f32; 3],
    pub material: u8,
    pub casts_shadow: bool,
    pub cull_distance: f32,
    pub shadow_distance: f32,
    pub impostor_distance: f32,
}

impl MeshAsset {
    pub fn material(mut self, material: crate::world_api::Material) -> Self {
        self.material = material.index();
        self
    }

    pub fn shadows(mut self, casts: bool) -> Self {
        self.casts_shadow = casts;
        self
    }

    pub fn cull_beyond(mut self, metres: f32) -> Self {
        self.cull_distance = metres;
        self
    }

    pub fn shape(shape: Shape, size: Vec3, color: [f32; 3]) -> MeshAsset {
        MeshAsset {
            source: MeshSource::Shape(shape),
            size,
            color,
            material: crate::enums::MATERIAL_PLASTIC,
            casts_shadow: true,
            cull_distance: 0.0,
            shadow_distance: 0.0,
            impostor_distance: 0.0,
        }
    }

    pub fn parts(parts: Vec<MeshPart>) -> MeshAsset {
        MeshAsset {
            source: MeshSource::Parts(parts),
            size: Vec3::ONE,
            color: [1.0; 3],
            material: crate::enums::MATERIAL_PLASTIC,
            casts_shadow: true,
            cull_distance: 0.0,
            shadow_distance: 0.0,
            impostor_distance: 0.0,
        }
    }

    pub fn part_geometry(&self, index: usize) -> Option<&MeshGeometry> {
        match &self.source {
            MeshSource::Parts(parts) => parts.get(index)?.geometry.as_ref(),
            _ => None,
        }
    }

    pub fn part_worn(&self, index: usize) -> Option<&WornSurface> {
        match &self.source {
            MeshSource::Parts(parts) => parts.get(index)?.worn.as_deref(),
            _ => None,
        }
    }

    pub fn part_shapes(&self) -> Vec<(Shape, Vec3)> {
        match &self.source {
            MeshSource::Shape(shape) => vec![(*shape, self.size)],
            MeshSource::Asset(_) => vec![(Shape::Block, self.size)],
            MeshSource::Parts(parts) => parts.iter().map(|p| (p.shape, p.size)).collect(),
        }
    }

    pub fn radius(&self) -> f32 {
        match &self.source {
            MeshSource::Parts(parts) => parts
                .iter()
                .map(|p| p.offset.length() + p.size.length() * 0.5)
                .fold(0.0, f32::max),
            _ => self.size.length() * 0.5,
        }
    }

    fn key(&self) -> String {
        format!(
            "{:?}|{:?}|{:?}|{}|{}|{}|{}|{}",
            self.source,
            self.size.to_array().map(f32::to_bits),
            self.color.map(f32::to_bits),
            self.material,
            self.casts_shadow,
            self.cull_distance.to_bits(),
            self.shadow_distance.to_bits(),
            self.impostor_distance.to_bits()
        )
    }
}

#[derive(Default)]
pub struct MeshTable {
    assets: Vec<MeshAsset>,
    by_key: FxHashMap<String, u32>,
    revision: u64,
}

impl MeshTable {
    pub fn intern(&mut self, asset: MeshAsset) -> u32 {
        let key = asset.key();
        if let Some(&handle) = self.by_key.get(&key) {
            return handle;
        }
        self.assets.push(asset);
        let handle = self.assets.len() as u32;
        self.by_key.insert(key, handle);
        self.revision += 1;
        handle
    }

    pub fn get(&self, handle: u32) -> Option<&MeshAsset> {
        handle
            .checked_sub(1)
            .and_then(|i| self.assets.get(i as usize))
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &MeshAsset)> {
        self.assets
            .iter()
            .enumerate()
            .map(|(i, a)| (i as u32 + 1, a))
    }

    pub fn len(&self) -> usize {
        self.assets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

pub fn picture_tint(texture_id: &str) -> Option<[f32; 3]> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static TINTS: Mutex<Option<HashMap<String, Option<[f32; 3]>>>> = Mutex::new(None);
    let texture_id = texture_id.trim();
    if texture_id.is_empty() {
        return None;
    }
    if let Some(known) = TINTS
        .lock()
        .ok()
        .and_then(|tints| tints.as_ref()?.get(texture_id).copied())
    {
        return known;
    }
    let tint = read_picture_tint(texture_id);
    if let Ok(mut tints) = TINTS.lock() {
        tints
            .get_or_insert_with(HashMap::new)
            .insert(texture_id.to_owned(), tint);
    }
    tint
}

fn read_picture_tint(texture_id: &str) -> Option<[f32; 3]> {
    let path = match crate::assets::AssetPath::parse(texture_id) {
        Ok(asset) => asset.join(&crate::assets::project_root()?),
        Err(_) => {
            let plain = std::path::Path::new(texture_id);
            if plain.is_absolute() {
                plain.to_path_buf()
            } else {
                crate::assets::project_root()?.join(plain)
            }
        }
    };
    let format = image::ImageFormat::from_path(&path).ok()?;
    let bytes = asterune_platform::fs::read(path).ok()?;
    let picture = image::load_from_memory_with_format(&bytes, format)
        .ok()?
        .thumbnail(64, 64)
        .to_rgba8();
    let to_linear = |c: u8| (f32::from(c) / 255.0).powf(2.2);
    let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
    for pixel in picture.pixels().filter(|pixel| pixel[3] >= 128) {
        for channel in 0..3 {
            sum[channel] += to_linear(pixel[channel]);
        }
        count += 1.0;
    }
    (count > 0.0).then(|| sum.map(|total| total / count))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum SavedMesh {
    Kept {
        source: SavedSource,
        size: [f32; 3],
        color: [f32; 3],
        material: u8,
        casts_shadow: bool,
        cull_distance: f32,
        shadow_distance: f32,
        impostor_distance: f32,
    },
    Imported,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum SavedSource {
    Shape(u8),
    Asset(String),
    Parts(Vec<SavedPart>),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedPart {
    shape: u8,
    size: [f32; 3],
    color: [f32; 3],
    offset: [f32; 3],
    rotation: [f32; 4],
    sways: bool,
    material: Option<u8>,
}

impl MeshTable {
    pub(crate) fn save(&self) -> Vec<SavedMesh> {
        self.assets.iter().map(SavedMesh::of).collect()
    }

    pub(crate) fn load(&mut self, saved: &[SavedMesh]) -> Vec<u32> {
        *self = MeshTable {
            revision: self.revision + 1,
            ..MeshTable::default()
        };
        let mut boxes = Vec::new();
        for (index, mesh) in saved.iter().enumerate() {
            let asset = match mesh.asset() {
                Some(asset) => asset,
                None => {
                    boxes.push(index as u32 + 1);
                    MeshAsset::shape(Shape::Block, Vec3::ONE, [1.0; 3])
                }
            };
            let key = asset.key();
            self.assets.push(asset);
            self.by_key.entry(key).or_insert(index as u32 + 1);
        }
        boxes
    }
}

impl SavedMesh {
    fn of(asset: &MeshAsset) -> SavedMesh {
        let source = match &asset.source {
            MeshSource::Shape(shape) => SavedSource::Shape(*shape as u8),
            MeshSource::Asset(id) => SavedSource::Asset(id.clone()),
            MeshSource::Parts(parts) => {
                if parts.iter().any(|part| part.geometry.is_some()) {
                    return SavedMesh::Imported;
                }
                SavedSource::Parts(
                    parts
                        .iter()
                        .map(|part| SavedPart {
                            shape: part.shape as u8,
                            size: part.size.to_array(),
                            color: part.color,
                            offset: part.offset.to_array(),
                            rotation: part.rotation.to_array(),
                            sways: part.sways,
                            material: part.material,
                        })
                        .collect(),
                )
            }
        };
        SavedMesh::Kept {
            source,
            size: asset.size.to_array(),
            color: asset.color,
            material: asset.material,
            casts_shadow: asset.casts_shadow,
            cull_distance: asset.cull_distance,
            shadow_distance: asset.shadow_distance,
            impostor_distance: asset.impostor_distance,
        }
    }

    fn asset(&self) -> Option<MeshAsset> {
        let SavedMesh::Kept {
            source,
            size,
            color,
            material,
            casts_shadow,
            cull_distance,
            shadow_distance,
            impostor_distance,
        } = self
        else {
            return None;
        };
        let source = match source {
            SavedSource::Shape(shape) => MeshSource::Shape(Shape::from_wire_id(*shape)),
            SavedSource::Asset(id) => MeshSource::Asset(id.clone()),
            SavedSource::Parts(parts) => MeshSource::Parts(
                parts
                    .iter()
                    .map(|part| MeshPart {
                        shape: Shape::from_wire_id(part.shape),
                        size: Vec3::from_array(part.size),
                        color: part.color,
                        offset: Vec3::from_array(part.offset),
                        rotation: asterune_entities::glam::Quat::from_array(part.rotation),
                        sways: part.sways,
                        geometry: None,
                        material: part.material,
                        worn: None,
                    })
                    .collect(),
            ),
        };
        Some(MeshAsset {
            source,
            size: Vec3::from_array(*size),
            color: *color,
            material: *material,
            casts_shadow: *casts_shadow,
            cull_distance: *cull_distance,
            shadow_distance: *shadow_distance,
            impostor_distance: *impostor_distance,
        })
    }
}
