const MATERIAL_FLAG_SCRIPT: u32 = 64u;
const SCRIPT_CLOCK_ROW: u32 = 0u;

struct SurfaceInput {
    position: vec3<f32>,
    normal: vec3<f32>,
    object_position: vec3<f32>,
    object_normal: vec3<f32>,
    uv: vec2<f32>,
    view_direction: vec3<f32>,
    view_distance: f32,
}

struct SurfaceOutput {
    color: vec4<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    emission: f32,
    occlusion: f32,
}

var<private> script_param_row: u32;

fn script_row(slot: u32) -> MaterialEntry {
    let rows = arrayLength(&material_table.entries);
    if slot == 0u || slot > MATERIAL_VARIANT_ROWS || rows < MATERIAL_VARIANT_ROWS {
        return material_table.entries[0];
    }
    return material_table.entries[rows - MATERIAL_VARIANT_ROWS + slot - 1u];
}

fn param(i: u32) -> vec4<f32> {
    if script_param_row == 0u {
        return vec4<f32>(0.0);
    }
    let row = script_row(script_param_row);
    switch i {
        case 0u: { return row.coat; }
        case 1u: { return row.sheen; }
        case 2u: { return row.specular; }
        case 3u: { return row.subsurface; }
        case 4u: { return row.emissive; }
        case 5u: { return row.relief; }
        case 6u: { return row.overrides; }
        case 7u: { return row.tint; }
        default: { return vec4<f32>(0.0); }
    }
}

fn time() -> f32 {
    if SCRIPT_CLOCK_ROW == 0u {
        return 0.0;
    }
    return script_row(SCRIPT_CLOCK_ROW).tiling;
}

fn surface_script(index: u32, input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {
    return base;
}
