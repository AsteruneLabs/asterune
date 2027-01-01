const MATERIAL_PLASTIC: u32 = 0u;
const MATERIAL_GLOSSY_PLASTIC: u32 = 1u;
const MATERIAL_GLOW: u32 = 2u;
const MATERIAL_GRASS: u32 = 44u;
const MATERIAL_GROUND: u32 = 45u;
const MATERIAL_SAND: u32 = 47u;
const MATERIAL_GRAVEL: u32 = 48u;
const MATERIAL_MOSS: u32 = 49u;
const MATERIAL_FOLIAGE: u32 = 50u;
const MATERIAL_HAY: u32 = 54u;
const MATERIAL_THATCH: u32 = 55u;
const MATERIAL_SNOW: u32 = 51u;
const MATERIAL_ICE: u32 = 52u;
const MATERIAL_FABRIC: u32 = 56u;
const MATERIAL_DENIM: u32 = 57u;
const MATERIAL_WOOL: u32 = 58u;
const MATERIAL_CARPET: u32 = 59u;
const MATERIAL_WATER: u32 = 61u;

const MATERIAL_MODEL_PACK: u32 = 1u;
const MATERIAL_MODEL_PROCEDURAL: u32 = 2u;

const MATERIAL_FLAG_HAS_NORMAL: u32 = 1u;
const MATERIAL_FLAG_HAS_SURFACE: u32 = 2u;
const MATERIAL_FLAG_HAS_HEIGHT: u32 = 8u;
const MATERIAL_FLAG_VARIANT: u32 = 16u;

/// Must match `MATERIAL_VARIANT_ROWS` in `render/materials/material_library.rs`.
const MATERIAL_VARIANT_ROWS: u32 = 1024u;

struct MaterialEntry {
    model: u32,
    slot: u32,
    flags: u32,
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

    coat: vec4<f32>,
    sheen: vec4<f32>,
    specular: vec4<f32>,
    subsurface: vec4<f32>,
    emissive: vec4<f32>,
    relief: vec4<f32>,
    overrides: vec4<f32>,
    tint: vec4<f32>,
    picture_mean: vec4<f32>,
}

struct MaterialTable {
    entries: array<MaterialEntry>,
}

/// Rows of built-in materials; project materials' follow. Must match
/// `BUILT_IN_ROWS` in `render/materials/material_library.rs`.
const MATERIAL_BUILT_IN_ROWS: u32 = 256u;

@group(0) @binding(22) var<storage, read> material_table: MaterialTable;

@group(0) @binding(23) var t_pack_color: texture_2d_array<f32>;
@group(0) @binding(24) var t_pack_normal: texture_2d_array<f32>;
@group(0) @binding(25) var t_pack_surface: texture_2d_array<f32>;
@group(0) @binding(46) var t_pack_height: texture_2d_array<f32>;

fn material_id_of(packed: u32) -> u32 {
    return packed & 0xffu;
}

fn material_entry(packed: u32) -> MaterialEntry {
    let rows = arrayLength(&material_table.entries);
    let variant = packed >> 16u;
    if variant != 0u && variant <= MATERIAL_VARIANT_ROWS && rows >= MATERIAL_VARIANT_ROWS {
        let entry = material_table.entries[rows - MATERIAL_VARIANT_ROWS + variant - 1u];
        if (entry.flags & MATERIAL_FLAG_VARIANT) != 0u {
            return entry;
        }
    }
    let slot = (packed >> 8u) & 0xffu;
    let row = select(material_id_of(packed), MATERIAL_BUILT_IN_ROWS + slot - 1u, slot != 0u);
    if row < rows - min(rows, MATERIAL_VARIANT_ROWS) {
        return material_table.entries[row];
    }
    return MaterialEntry(
        MATERIAL_MODEL_PROCEDURAL,
        0u,
        0u,
        0u,
        0.2,
        1.0,
        0.0,
        8.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        220.0,
        vec4<f32>(0.0, 0.05, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 0.5),
        vec4<f32>(1.0, 1.0, 1.0, 0.0),
        vec4<f32>(1.0, 0.35, 0.25, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 0.2),
        vec4<f32>(1.5, 0.0, 0.0, 0.0),
        vec4<f32>(-1.0, -1.0, 0.0, 0.0),
        vec4<f32>(1.0, 1.0, 1.0, f32(material_id_of(packed))),
        vec4<f32>(0.0),
    );
}

fn material_entry_surface(entry: MaterialEntry) -> MaterialSurface {
    return MaterialSurface(
        vec3<f32>(1.0),
        entry.roughness,
        0.0,
        entry.emission,
        entry.reflectance,
        entry.metallic,
        1.0,
    );
}

fn material_draws_as(entry: MaterialEntry, packed: u32) -> u32 {
    if (entry.flags & MATERIAL_FLAG_VARIANT) != 0u {
        return u32(entry.tint.w + 0.5);
    }
    return material_id_of(packed);
}
