use std::path::{Path, PathBuf};

use asterune_core_types::assets;
use asterune_core_types::enums::{MATERIAL_ID_LIMIT, MATERIALS};
pub(crate) use asterune_core_types::materials::EMISSIVE_NITS_PER_SCENE_UNIT;
use asterune_core_types::materials::library;
use asterune_core_types::materials::pack::MaterialPack;
use asterune_core_types::materials::{
    LIBRARY_ID, MapKind, MaterialChannels, MaterialLibrary, MaterialManifest, ResolvedMaterial,
    encode,
};

use crate::project_assets;
use crate::render::block_compression;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::world_variants::MaterialFacts;

const PACK_LAYER_SIZE: u32 = encode::LAYER_SIZE;
const PACK_MIP_LEVELS: u32 = encode::MIP_LEVELS;

const MAX_PACK_LAYERS: usize = 256;
const MAX_PACK_LAYERS_UNCOMPRESSED: usize = 96;
const UNCOMPRESSED_SKIPPED_LEVELS: u32 = 1;

/// Rows for the built-in materials, one per `Enum.Material` id; project
/// materials follow. Must match `MATERIAL_BUILT_IN_ROWS` in
/// `materials/table.wgsl`.
pub(super) const BUILT_IN_ROWS: usize = MATERIAL_ID_LIMIT;

const MODEL_PACK: u32 = 1;
const MODEL_PROCEDURAL: u32 = 2;

const FLAG_HAS_NORMAL: u32 = 1 << 0;
const FLAG_HAS_SURFACE: u32 = 1 << 1;
const FLAG_HAS_HEIGHT: u32 = 1 << 3;
pub(super) const FLAG_VARIANT: u32 = 1 << 4;
pub(super) const FLAG_SCRIPT: u32 = 1 << 6;

/// Rows kept at the end of the table for `MaterialVariant`s and
/// `SurfaceAppearance`s, addressed by the slot in the material word's top
/// sixteen bits. Must match `MATERIAL_VARIANT_ROWS` in `materials/table.wgsl`.
pub(crate) const MATERIAL_VARIANT_ROWS: usize = 1024;

const HEIGHT_LAYER_SIZE: u32 = PACK_LAYER_SIZE / 2;
const HEIGHT_MIP_LEVELS: u32 = PACK_MIP_LEVELS - 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuMaterialEntry {
    pub(super) model: u32,
    slot: u32,
    pub(super) flags: u32,
    wang_tiles: u32,

    tiling: f32,
    normal_strength: f32,
    detail_strength: f32,
    detail_tiling: f32,

    roughness: f32,
    metallic: f32,
    reflectance: f32,
    emission: f32,

    brightness: f32,
    color_influence: f32,
    far_tiling: f32,
    far_distance: f32,

    pub(super) coat: [f32; 4],
    pub(super) sheen: [f32; 4],
    specular: [f32; 4],
    pub(super) subsurface: [f32; 4],
    emissive: [f32; 4],
    relief: [f32; 4],
    pub(super) overrides: [f32; 4],
    pub(super) tint: [f32; 4],
    picture_mean: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuMaterialEntry>() == 208);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackRef {
    BuiltIn(usize),
    Asset(usize),
}

pub(crate) struct MaterialPacks {
    built_in: Vec<MaterialPack>,
    assets: Vec<MaterialPack>,
    library: MaterialLibrary,
}

impl MaterialPacks {
    pub(crate) fn discover() -> Self {
        let built_in = read_built_in();
        let assets: Vec<MaterialPack> = project_assets::material_packs()
            .into_iter()
            .filter(|pack| pack.manifest.layer_size == PACK_LAYER_SIZE)
            .take(BUILT_IN_ROWS - 1)
            .collect();
        let library = MaterialLibrary::new(
            merged_manifest(built_in.iter().map(|pack| &pack.manifest)),
            assets.iter().map(|pack| pack.manifest.clone()).collect(),
        );
        tracing::info!(
            "Material library: {} materials, {} project materials",
            library.built_in().map_or(0, |pack| pack.materials.len()),
            library.assets().len()
        );
        install_material_library(library.clone());
        let mut packs = Self {
            built_in,
            assets,
            library,
        };
        packs
            .assets
            .sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        packs
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn empty() -> Self {
        let library = MaterialLibrary::default();
        install_material_library(library.clone());
        Self {
            built_in: Vec::new(),
            assets: Vec::new(),
            library,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn library(&self) -> &MaterialLibrary {
        &self.library
    }

    pub(crate) fn release_maps(&mut self) {
        for pack in self.built_in.iter_mut().chain(self.assets.iter_mut()) {
            pack.release_payload();
        }
    }

    fn pack(&self, source: PackRef) -> Option<&MaterialPack> {
        match source {
            PackRef::BuiltIn(index) => self.built_in.get(index),
            PackRef::Asset(index) => self.assets.get(index),
        }
    }

    fn locate(&self, resolved: &ResolvedMaterial<'_>) -> Option<(PackRef, usize)> {
        let name = &resolved.definition().material;
        if resolved.pack.id == LIBRARY_ID {
            self.built_in.iter().enumerate().find_map(|(index, pack)| {
                let entry = pack
                    .manifest
                    .materials
                    .iter()
                    .position(|e| e.material == *name)?;
                Some((PackRef::BuiltIn(index), entry))
            })
        } else {
            let index = self
                .assets
                .iter()
                .position(|pack| pack.manifest.id == resolved.pack.id)?;
            Some((PackRef::Asset(index), resolved.entry))
        }
    }
}

fn merged_manifest<'a>(
    mut files: impl Iterator<Item = &'a MaterialManifest>,
) -> Option<MaterialManifest> {
    let first = files.next()?;
    let mut merged = MaterialManifest {
        id: LIBRARY_ID.to_owned(),
        name: "Materials".to_owned(),
        ..first.clone()
    };
    for file in files {
        for entry in &file.materials {
            if !merged
                .materials
                .iter()
                .any(|known| known.material == entry.material)
            {
                merged.materials.push(entry.clone());
            }
        }
    }
    Some(merged)
}

fn read_built_in() -> Vec<MaterialPack> {
    use rayon::prelude::*;
    let shipped = assets::shipped().and_then(|shipped| shipped.built_in_materials());
    if let Some(bytes) = shipped {
        return library_pack(Path::new(library::SHIPPED_FILE), Ok(bytes))
            .into_iter()
            .collect();
    }
    let paths = library::files();
    if paths.is_empty() && !cfg!(target_family = "wasm") {
        tracing::warn!("No material library found; materials draw as their plain colours");
    }
    paths
        .into_par_iter()
        .filter_map(|path| library_pack(&path, asterune_platform::fs::read(&path)))
        .collect()
}

fn library_pack(path: &Path, bytes: std::io::Result<Vec<u8>>) -> Option<MaterialPack> {
    let parsed = bytes
        .map_err(|error| error.to_string())
        .and_then(|bytes| MaterialPack::parse(&bytes).map_err(|error| error.to_string()));
    match parsed {
        Err(error) => {
            tracing::warn!("Skipped material file {}: {error}", path.display());
            None
        }
        Ok(pack) if pack.manifest.id != LIBRARY_ID => {
            tracing::warn!(
                "Skipped {}: not part of the material library",
                path.display()
            );
            None
        }
        Ok(pack) if pack.manifest.layer_size != PACK_LAYER_SIZE => {
            tracing::warn!(
                "Skipped {}: layer size {} is not the library's {PACK_LAYER_SIZE}",
                path.display(),
                pack.manifest.layer_size
            );
            None
        }
        Ok(pack) => Some(pack),
    }
}

pub(crate) fn discover_library() -> MaterialLibrary {
    const PREFIX_BYTES: usize = 256 * 1024;

    let shipped = assets::shipped().and_then(|shipped| shipped.built_in_materials());
    let heads: Vec<(PathBuf, Vec<u8>)> = match shipped {
        Some(bytes) => vec![(PathBuf::from(library::SHIPPED_FILE), bytes)],
        None => library::files()
            .into_iter()
            .filter_map(|path| {
                let mut file = asterune_platform::fs::File::open(&path).ok()?;
                let mut head = vec![0u8; PREFIX_BYTES];
                let read = read_prefix(&mut file, &mut head);
                head.truncate(read);
                Some((path, head))
            })
            .collect(),
    };
    let files: Vec<MaterialManifest> = heads
        .into_iter()
        .filter_map(|(path, head)| {
            MaterialPack::read_manifest(&head)
                .inspect_err(|error| {
                    tracing::warn!("Skipped material file {}: {error}", path.display())
                })
                .ok()
                .filter(|manifest| manifest.id == LIBRARY_ID)
        })
        .collect();
    let library = MaterialLibrary::new(
        merged_manifest(files.iter()),
        project_assets::material_manifests(),
    );
    install_material_library(library.clone());
    library
}

fn read_prefix(file: &mut asterune_platform::fs::File, buffer: &mut [u8]) -> usize {
    use std::io::Read;

    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    filled
}

fn pack_layers(packs: &MaterialPacks, limit: usize) -> Vec<(PackRef, usize)> {
    let built_in = packs.built_in.iter().enumerate().flat_map(|(index, pack)| {
        (0..pack.manifest.materials.len()).map(move |entry| (PackRef::BuiltIn(index), entry))
    });
    let assets = packs.assets.iter().enumerate().flat_map(|(index, pack)| {
        (0..pack.manifest.materials.len()).map(move |entry| (PackRef::Asset(index), entry))
    });
    built_in
        .chain(assets)
        .filter(|(source, entry)| {
            packs
                .pack(*source)
                .is_some_and(|pack| !pack.manifest.materials[*entry].maps.is_empty())
        })
        .take(limit)
        .collect()
}

fn layer_limit(compressed: bool) -> usize {
    if compressed {
        MAX_PACK_LAYERS
    } else {
        MAX_PACK_LAYERS_UNCOMPRESSED
    }
}

pub(crate) fn table_row(packed: u32) -> usize {
    let slot = ((packed >> 8) & 0xff) as usize;
    if slot == 0 {
        (packed & 0xff) as usize
    } else {
        BUILT_IN_ROWS + slot - 1
    }
}

pub(crate) fn build_material_table(
    packs: &MaterialPacks,
    compressed: bool,
) -> Vec<GpuMaterialEntry> {
    let layers = pack_layers(packs, layer_limit(compressed));
    let mut table =
        vec![GpuMaterialEntry::procedural(); BUILT_IN_ROWS + packs.library.assets().len()];
    for (material, (name, _)) in MATERIALS.iter().enumerate() {
        let mut row = packs
            .library
            .resolve("", material as u8)
            .map_or_else(GpuMaterialEntry::procedural, |resolved| {
                row_for(packs, &layers, &resolved)
            });
        if row.relief[3] < 0.0 {
            row.relief[3] = diffuse_roughness(name);
        }
        row.tint[3] = material as f32;
        if matches!(*name, "Fabric" | "Denim" | "Wool" | "Carpet") {
            row.overrides[3] = 1.0;
        }
        table[material] = row;
    }
    for (index, asset) in packs.library.assets().iter().enumerate() {
        let base = asset.materials[0].material.as_str();
        let material = asterune_core_types::enums::material_id(base).unwrap_or(0);
        let Some(resolved) = packs.library.resolve(&asset.id, material) else {
            continue;
        };
        let mut row = row_for(packs, &layers, &resolved);
        if row.relief[3] < 0.0 {
            row.relief[3] = diffuse_roughness(base);
        }
        row.tint[3] = f32::from(material);
        table[BUILT_IN_ROWS + index] = row;
    }
    table.extend(std::iter::repeat_n(
        GpuMaterialEntry::procedural(),
        MATERIAL_VARIANT_ROWS,
    ));
    table
}

pub(crate) fn diffuse_roughness(material: &str) -> f32 {
    match material {
        "Terracotta" | "Sand" | "Mud" | "Ground" | "Lava" | "Basalt" => 0.55,
        "Concrete" | "Plaster" | "Stucco" | "Brick" | "Asphalt" | "Sandstone" | "Limestone"
        | "Rock" | "Gravel" | "Cardboard" | "Cork" | "Bark" | "Moss" => 0.45,
        "Fabric" | "Denim" | "Wool" | "Carpet" | "Hay" | "Thatch" | "Wicker" | "Pavers"
        | "RoofShingles" => 0.4,
        "Slate" | "Granite" | "Cobblestone" | "Paper" | "Snow" | "Grass" | "Foliage" => 0.3,
        "Wood" | "WoodPlanks" | "Plywood" | "Parquet" | "Leather" | "Rubber" | "Plastic" => 0.15,
        _ => 0.0,
    }
}

fn row_for(
    packs: &MaterialPacks,
    layers: &[(PackRef, usize)],
    resolved: &ResolvedMaterial<'_>,
) -> GpuMaterialEntry {
    let definition = resolved.definition();
    let params = definition.params;
    let mut entry = GpuMaterialEntry {
        model: MODEL_PROCEDURAL,
        slot: 0,
        flags: 0,
        wang_tiles: params.wang_tiles,
        tiling: params.tiling,
        normal_strength: params.normal_strength,
        detail_strength: params.detail_strength,
        detail_tiling: params.detail_tiling,
        roughness: params.roughness,
        metallic: params.metallic,
        reflectance: params.reflectance,
        emission: params.emission,
        brightness: params.brightness,
        color_influence: params.color_influence,
        far_tiling: params.far_tiling,
        far_distance: params.far_distance * 0.28,
        ..GpuMaterialEntry::procedural()
    };
    entry.apply_channels(&definition.channels);
    entry.relief[1] *= 0.28;

    let located = packs.locate(resolved);
    match located.and_then(|found| layers.iter().position(|layer| *layer == found)) {
        Some(layer) if !definition.maps.is_empty() => {
            entry.model = MODEL_PACK;
            entry.slot = layer as u32;
            if definition.has_map(MapKind::Normal) {
                entry.flags |= FLAG_HAS_NORMAL;
            }
            if definition.has_map(MapKind::Surface) {
                entry.flags |= FLAG_HAS_SURFACE;
            }
            if definition.has_map(MapKind::Height) {
                entry.flags |= FLAG_HAS_HEIGHT;
            }
            entry.picture_mean = located
                .and_then(|(source, _)| packs.pack(source))
                .and_then(|pack| pack.color_mean(&definition.material))
                .map_or([0.0; 4], |[r, g, b]| {
                    [r, g, b, 0.2126 * r + 0.7152 * g + 0.0722 * b]
                });
        }
        _ => {
            if !definition.maps.is_empty() {
                entry.roughness = entry.roughness.min(0.8);
                entry.metallic = 0.0;
            }
        }
    }
    entry
}

pub(crate) fn pack_layer_count(packs: &MaterialPacks, compressed: bool) -> usize {
    pack_layers(packs, layer_limit(compressed)).len()
}

pub(crate) fn create_material_table_buffer(
    device: &wgpu::Device,
    table: &[GpuMaterialEntry],
) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;

    let fallback = [GpuMaterialEntry::procedural()];
    let rows = if table.is_empty() {
        &fallback[..]
    } else {
        table
    };
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("material_table"),
        contents: bytemuck::cast_slice(rows),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    })
}

#[derive(Clone)]
pub(crate) struct PackTextureViews {
    pub(crate) color: wgpu::TextureView,
    pub(crate) normal: wgpu::TextureView,
    pub(crate) surface: wgpu::TextureView,
    pub(crate) height: wgpu::TextureView,
}

pub(crate) struct LoadedMaterials {
    pub(crate) library: MaterialPacks,
    pub(crate) textures: PackTextureViews,
    pub(crate) rows: MaterialRows,
    pub(crate) table: wgpu::Buffer,
}

impl LoadedMaterials {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut library = MaterialPacks::discover();
        let compressed = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let textures = create_pack_texture_views(device, queue, &library);
        let table = build_material_table(&library, compressed);
        tracing::debug!(
            "Material pack layers uploaded: {}",
            pack_layer_count(&library, compressed)
        );
        library.release_maps();
        Self {
            library,
            textures,
            rows: MaterialRows::new(&table),
            table: create_material_table_buffer(device, &table),
        }
    }
}

pub(crate) fn create_pack_texture_views(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    packs: &MaterialPacks,
) -> PackTextureViews {
    let compressed = device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
    let layers = pack_layers(packs, layer_limit(compressed));
    let layer_count = layers.len().max(1) as u32;
    let skipped = if compressed {
        0
    } else {
        UNCOMPRESSED_SKIPPED_LEVELS
    };

    let make = |kind: MapKind, label: &str| {
        let format = pack_texture_format(kind, compressed);
        let (edge, levels) = if kind == MapKind::Height {
            (HEIGHT_LAYER_SIZE, HEIGHT_MIP_LEVELS)
        } else {
            (PACK_LAYER_SIZE, PACK_MIP_LEVELS)
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: edge >> skipped,
                height: edge >> skipped,
                depth_or_array_layers: layer_count,
            },
            mip_level_count: levels - skipped,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        for (layer, (source, entry)) in layers.iter().enumerate() {
            let Some(pack) = packs.pack(*source) else {
                continue;
            };
            let Some(bytes) = pack.map_bytes(*entry, kind) else {
                continue;
            };
            let block_format = pack.manifest.materials[*entry]
                .chunk(kind)
                .map(|chunk| chunk.format)
                .unwrap_or_default();
            write_mip_chain(
                queue,
                &texture,
                layer as u32,
                bytes,
                block_format,
                compressed,
                edge,
                levels,
                skipped,
            );
        }

        texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some(label),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    };

    PackTextureViews {
        color: make(MapKind::Color, "material_pack_color"),
        normal: make(MapKind::Normal, "material_pack_normal"),
        surface: make(MapKind::Surface, "material_pack_surface"),
        height: make(MapKind::Height, "material_pack_height"),
    }
}

fn pack_texture_format(kind: MapKind, compressed: bool) -> wgpu::TextureFormat {
    match (kind, compressed) {
        (MapKind::Color, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
        (MapKind::Color, false) => wgpu::TextureFormat::Rgba8UnormSrgb,
        (MapKind::Normal, true) => wgpu::TextureFormat::Bc3RgbaUnorm,
        (MapKind::Surface, true) => wgpu::TextureFormat::Bc1RgbaUnorm,
        (MapKind::Height, true) => wgpu::TextureFormat::Bc4RUnorm,
        (MapKind::Height, false) => wgpu::TextureFormat::R8Unorm,
        (_, false) => wgpu::TextureFormat::Rgba8Unorm,
    }
}

fn write_mip_chain(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    layer: u32,
    payload: &[u8],
    format: asterune_core_types::materials::BlockFormat,
    compressed: bool,
    edge: u32,
    levels: u32,
    skipped: u32,
) {
    use asterune_core_types::materials::BlockFormat;

    let block_bytes = format.block_bytes();
    let mut offset = 0usize;
    for source_mip in 0..levels {
        let size = (edge >> source_mip).max(1);
        let blocks = size.div_ceil(4).max(1);
        let length = (blocks * blocks * block_bytes) as usize;
        let Some(level) = payload.get(offset..offset + length) else {
            return;
        };
        offset += length;
        let Some(mip) = source_mip.checked_sub(skipped) else {
            continue;
        };

        let origin = wgpu::Origin3d {
            x: 0,
            y: 0,
            z: layer,
        };
        if compressed {
            let extent = wgpu::Extent3d {
                width: size.max(4),
                height: size.max(4),
                depth_or_array_layers: 1,
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: mip,
                    origin,
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(blocks * block_bytes),
                    rows_per_image: Some(blocks),
                },
                extent,
            );
        } else {
            let extent = wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            };
            let pixels = match format {
                BlockFormat::Bc1 => block_compression::decode_bc1(level, size, size),
                BlockFormat::Bc3 => block_compression::decode_bc3(level, size, size),
                BlockFormat::Bc4 => encode::decode_level(level, size, format)
                    .into_iter()
                    .map(|texel| texel[0])
                    .collect(),
            };
            let bytes_per_texel = if format == BlockFormat::Bc4 { 1 } else { 4 };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: mip,
                    origin,
                    aspect: wgpu::TextureAspect::All,
                },
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * bytes_per_texel),
                    rows_per_image: Some(size),
                },
                extent,
            );
        }
    }
}

impl GpuMaterialEntry {
    #[cfg(feature = "render-terrain")]
    pub(crate) fn relief_depth(&self) -> f32 {
        if self.flags & FLAG_HAS_HEIGHT == 0 {
            return 0.0;
        }
        self.relief[1].max(0.0)
    }

    pub(super) fn procedural() -> Self {
        let mut entry = Self {
            model: MODEL_PROCEDURAL,
            tiling: 0.2,
            normal_strength: 1.0,
            detail_tiling: 8.0,
            roughness: 1.0,
            brightness: 1.0,
            color_influence: 1.0,
            far_distance: 61.6,
            overrides: [-1.0, -1.0, 0.0, 0.0],
            tint: [1.0, 1.0, 1.0, 0.0],
            relief: [1.5, 0.0, 0.0, -1.0],
            ..Self::default()
        };
        entry.apply_channels(&MaterialChannels::default());
        entry
    }

    pub(super) fn apply_channels(&mut self, channels: &MaterialChannels) {
        let c = channels.clamped();
        self.coat = [
            c.clearcoat,
            c.clearcoat_roughness,
            c.anisotropy,
            c.anisotropy_direction.to_radians(),
        ];
        self.sheen = [
            c.sheen_color[0] * c.sheen,
            c.sheen_color[1] * c.sheen,
            c.sheen_color[2] * c.sheen,
            c.sheen_roughness,
        ];
        self.specular = [
            c.specular_tint[0],
            c.specular_tint[1],
            c.specular_tint[2],
            c.transmission,
        ];
        self.subsurface = [
            c.subsurface_color[0],
            c.subsurface_color[1],
            c.subsurface_color[2],
            c.subsurface,
        ];
        let nits = c.emissive_strength / EMISSIVE_NITS_PER_SCENE_UNIT;
        self.emissive = [
            c.emissive_color[0] * nits,
            c.emissive_color[1] * nits,
            c.emissive_color[2] * nits,
            c.thickness,
        ];
        let diffuse_roughness = if c.diffuse_roughness >= 0.0 {
            c.diffuse_roughness
        } else {
            self.relief[3]
        };
        self.relief = [c.ior, c.parallax_depth, c.tiling_break, diffuse_roughness];
    }

    pub(crate) fn transmissive(&self) -> bool {
        self.specular[3] > 0.0
    }

    pub(crate) fn is_variant(&self) -> bool {
        self.flags & FLAG_VARIANT != 0
    }

    pub(crate) fn facts(&self) -> MaterialFacts {
        MaterialFacts {
            layers: self.coat[0] > 0.0
                || self.coat[2] > 0.0
                || self.sheen[..3].iter().any(|value| *value > 0.0)
                || self.subsurface[3] > 0.0,
            transmission: self.transmissive(),
            pack: self.model == MODEL_PACK,
            script: self.flags & FLAG_SCRIPT != 0,
        }
    }

    pub(super) fn run_script(&mut self, index: u32, parameters: u32) {
        self.flags = (self.flags & 0xff & !FLAG_SCRIPT)
            | FLAG_SCRIPT
            | ((parameters & 0xffff) << 8)
            | ((index & 0xff) << 24);
    }

    pub(super) fn script_parameters(parameters: &[[f32; 4]]) -> Self {
        let mut row = Self::procedural();
        let mut values = [[0.0; 4]; 8];
        for (value, parameter) in values.iter_mut().zip(parameters) {
            *value = *parameter;
        }
        [
            row.coat,
            row.sheen,
            row.specular,
            row.subsurface,
            row.emissive,
            row.relief,
            row.overrides,
            row.tint,
        ] = values;
        row
    }

    pub(super) fn script_clock(seconds: f32) -> Self {
        Self {
            tiling: seconds,
            ..Self::procedural()
        }
    }
}

static INSTALLED: std::sync::OnceLock<std::sync::RwLock<std::sync::Arc<MaterialLibrary>>> =
    std::sync::OnceLock::new();

fn installed_cell() -> &'static std::sync::RwLock<std::sync::Arc<MaterialLibrary>> {
    INSTALLED
        .get_or_init(|| std::sync::RwLock::new(std::sync::Arc::new(MaterialLibrary::default())))
}

pub(crate) fn install_material_library(library: MaterialLibrary) {
    if let Ok(mut slot) = installed_cell().write() {
        *slot = std::sync::Arc::new(library);
    }
}

pub fn installed_material_library() -> std::sync::Arc<MaterialLibrary> {
    installed_cell()
        .read()
        .map(|slot| slot.clone())
        .unwrap_or_default()
}

pub(crate) fn installed_material_slot(asset: &str) -> u32 {
    material_slot(&installed_material_library(), asset)
}

pub(crate) fn material_slot(library: &MaterialLibrary, asset: &str) -> u32 {
    if asset.is_empty() {
        return 0;
    }
    library
        .asset_index(asset)
        .map_or(0, |index| index as u32 + 1)
}

pub(crate) fn want_pictures(material: u8, slot: u32) {
    if slot == 0 {
        library::want(material);
    }
}

pub(crate) fn packed_material(material: u8, slot: u32) -> u32 {
    u32::from(material) | (slot << 8)
}

#[derive(Clone, Debug)]
pub struct MaterialPictures {
    pub size: u32,
    pub color: Option<Vec<u8>>,
    pub normal: Option<Vec<u8>>,
    pub surface: Option<Vec<u8>>,
    pub params: asterune_core_types::materials::MaterialParams,
    pub mean: [f32; 4],
}

pub fn material_pictures(asset: &str, material: u8) -> Option<MaterialPictures> {
    use asterune_core_types::materials::BlockFormat;
    let library = installed_material_library();
    let library = if library.is_empty() || (!asset.is_empty() && library.asset(asset).is_none()) {
        discover_library();
        installed_material_library()
    } else {
        library
    };
    let resolved = library.resolve(asset, material)?;
    let definition = resolved.definition();
    if definition.maps.is_empty() {
        return None;
    }
    let pack = if resolved.pack.id == LIBRARY_ID {
        library::want(material);
        library::files().into_iter().find_map(|path| {
            let bytes = asterune_platform::fs::read(path).ok()?;
            let head = MaterialPack::read_manifest(&bytes).ok()?;
            (head.id == LIBRARY_ID
                && head
                    .materials
                    .iter()
                    .any(|e| e.material == definition.material))
            .then(|| MaterialPack::parse(&bytes).ok())
            .flatten()
        })?
    } else {
        project_assets::material_packs()
            .into_iter()
            .find(|pack| pack.manifest.id == resolved.pack.id)?
    };
    let entry = pack
        .manifest
        .materials
        .iter()
        .position(|entry| entry.material == definition.material)?;
    let mut size = 0;
    let mut decode = |map: MapKind| -> Option<Vec<u8>> {
        let chunk = pack.manifest.materials[entry].chunk(map)?;
        let bytes = pack.map_bytes(entry, map)?;
        let (edge, _) = chunk.extent(&pack.manifest);
        let blocks = edge.div_ceil(4).max(1);
        let level = bytes.get(..(blocks * blocks * chunk.format.block_bytes()) as usize)?;
        let pixels = match chunk.format {
            BlockFormat::Bc1 => block_compression::decode_bc1(level, edge, edge),
            BlockFormat::Bc3 => block_compression::decode_bc3(level, edge, edge),
            BlockFormat::Bc4 => return None,
        };
        if size != 0 && size != edge {
            return None;
        }
        size = edge;
        Some(pixels)
    };
    let color = decode(MapKind::Color);
    let normal = decode(MapKind::Normal);
    let surface = decode(MapKind::Surface);
    let mean = pack
        .color_mean(&definition.material)
        .map_or([0.0; 4], |[r, g, b]| {
            [r, g, b, 0.2126 * r + 0.7152 * g + 0.0722 * b]
        });
    (size > 0).then_some(MaterialPictures {
        size,
        color,
        normal,
        surface,
        params: definition.params,
        mean,
    })
}

#[cfg(test)]
mod tests {
    use asterune_core_types::enums;

    use super::*;

    fn id_of(name: &str) -> u8 {
        enums::material_id(name).expect("a built-in material")
    }

    fn row(table: &[GpuMaterialEntry], packed: u32) -> GpuMaterialEntry {
        table[table_row(packed)]
    }

    #[test]
    fn empty_library_uses_untextured_materials() {
        let packs = MaterialPacks::empty();
        assert_eq!(pack_layer_count(&packs, true), 0);
        let table = build_material_table(&packs, true);
        assert_eq!(table.len(), BUILT_IN_ROWS + MATERIAL_VARIANT_ROWS);
        let brick = row(&table, packed_material(id_of("Brick"), 0));
        assert_eq!(brick.model, MODEL_PROCEDURAL);
        assert_eq!(brick.tint[3], f32::from(id_of("Brick")));
    }

    #[test]
    fn project_material_rows_follow_built_in_rows() {
        assert_eq!(table_row(packed_material(9, 0)), 9);
        assert_eq!(table_row(packed_material(9, 1)), BUILT_IN_ROWS);
        assert_eq!(table_row(packed_material(255, 3)), BUILT_IN_ROWS + 2);
    }

    #[test]
    fn packed_material_layout() {
        assert_eq!(packed_material(9, 0), 9);
        assert_eq!(packed_material(9, 3), 9 | (3 << 8));
        assert_eq!(packed_material(255, 7) & 0xff, 255);
        assert_eq!(packed_material(255, 7) >> 8, 7);
    }

    #[test]
    fn procedural_material_entry_is_neutral() {
        let plain = GpuMaterialEntry::procedural();
        assert_eq!(plain.coat[0], 0.0);
        assert_eq!(plain.coat[2], 0.0);
        assert_eq!(plain.sheen[..3], [0.0; 3]);
        assert_eq!(plain.specular, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(plain.subsurface[3], 0.0);
        assert_eq!(plain.emissive[..3], [0.0; 3]);
        assert_eq!(plain.relief[1..3], [0.0, 0.0]);
        assert!(!plain.transmissive());
    }

    #[test]
    fn library_covers_every_part_material() {
        let packs = MaterialPacks::discover();
        let library = packs
            .library()
            .built_in()
            .expect("the checkout has a material library");
        for (index, (name, _)) in enums::MATERIALS.iter().enumerate() {
            let category = enums::material_category(index as u8);
            let named = library.find(name).is_some();
            if category == enums::MaterialCategory::Special {
                assert!(!named, "{name} is not a surface");
            } else {
                assert!(named, "the library has no {name}");
            }
        }
    }

    #[test]
    fn library_rows_include_textures() {
        let packs = MaterialPacks::discover();
        let table = build_material_table(&packs, true);
        assert_eq!(
            table.len(),
            BUILT_IN_ROWS + packs.library().assets().len() + MATERIAL_VARIANT_ROWS
        );
        for name in [
            "Brick",
            "Basalt",
            "Rock",
            "Snow",
            "Mud",
            "Asphalt",
            "TreadPlate",
        ] {
            let entry = row(&table, packed_material(id_of(name), 0));
            assert_eq!(entry.model, MODEL_PACK, "{name} has no pictures");
            assert_ne!(entry.flags & FLAG_HAS_NORMAL, 0, "{name} has no normal map");
            assert_ne!(entry.flags & FLAG_HAS_HEIGHT, 0, "{name} has no height map");
            assert!(entry.picture_mean[3] > 0.0, "{name} has no mean colour");
        }
        for name in ["Plastic", "GlossyPlastic", "Glow", "Glass"] {
            assert_eq!(
                row(&table, packed_material(id_of(name), 0)).model,
                MODEL_PROCEDURAL,
                "{name} is figures only"
            );
        }
        let layers: std::collections::HashSet<u32> = enums::MATERIALS
            .iter()
            .enumerate()
            .map(|(index, _)| row(&table, packed_material(index as u8, 0)))
            .filter(|entry| entry.model == MODEL_PACK)
            .map(|entry| entry.slot)
            .collect();
        assert_eq!(
            layers.len(),
            pack_layer_count(&packs, true),
            "one layer each"
        );

        let cobbles = row(&table, packed_material(id_of("Cobblestone"), 0));
        assert!(
            (cobbles.relief[1] - 0.35 * 0.28).abs() < 1e-5,
            "depth is converted to metres: {}",
            cobbles.relief[1]
        );
        assert!(row(&table, packed_material(id_of("BrushedMetal"), 0)).coat[2] > 0.5);
        assert!(row(&table, packed_material(id_of("Ceramic"), 0)).coat[0] > 0.5);
        assert!(row(&table, packed_material(id_of("Wool"), 0)).sheen[0] > 0.0);
        let takes_colour = |name| row(&table, packed_material(id_of(name), 0)).overrides[3];
        assert_eq!([takes_colour("Wool"), takes_colour("Moss")], [1.0, 0.0]);
        assert!(row(&table, packed_material(id_of("Glass"), 0)).transmissive());
        assert!(row(&table, packed_material(id_of("Ice"), 0)).transmissive());
        assert!(row(&table, packed_material(id_of("Glow"), 0)).emission > 1.0);
    }

    #[test]
    fn shader_material_ids_match_enum() {
        let table = asterune_shaders::source("materials/table");
        let mut checked = 0;
        for line in table.lines() {
            let Some(rest) = line.strip_prefix("const MATERIAL_") else {
                continue;
            };
            let Some((name, value)) = rest.split_once(": u32 = ") else {
                continue;
            };
            if name.starts_with("MODEL_") || name.starts_with("FLAG_") || name.contains("ROWS") {
                continue;
            }
            let pascal: String = name
                .split('_')
                .map(|word| {
                    let lower = word.to_ascii_lowercase();
                    let mut chars = lower.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_ascii_uppercase().to_string() + chars.as_str()
                    })
                })
                .collect();
            let id: u32 = value.trim_end_matches("u;").parse().expect("a u32 literal");
            assert_eq!(
                enums::material_id(&pascal).map(u32::from),
                Some(id),
                "{name}"
            );
            checked += 1;
        }
        assert!(checked >= 10, "read the ids: {checked}");
    }
}
