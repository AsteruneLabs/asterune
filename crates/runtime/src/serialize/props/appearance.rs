use super::value::{get_bool, get_color, get_content, get_f32, get_ref, get_string, get_u32};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Decal => {
            let tiled = get_bool(p, "Tiled").unwrap_or(false);
            Component::FaceAppearance {
                texture: get_content(p, "Texture").unwrap_or_default(),
                face: get_u32(p, "Face").unwrap_or(5) as u8,
                transparency: get_f32(p, "Transparency").unwrap_or(0.0),
                metres_per_tile_u: get_f32(p, "MetersPerTileU").unwrap_or(0.5),
                metres_per_tile_v: get_f32(p, "MetersPerTileV").unwrap_or(0.5),
                tiled,
            }
        }
        MaterialVariant => {
            let defaults = crate::instance::MaterialVariantComponent::default();
            Component::MaterialVariant(crate::instance::MaterialVariantComponent {
                base_material: get_u32(p, "BaseMaterial").map_or(defaults.base_material, |value| {
                    value.min(crate::enums::MATERIALS.len() as u32 - 1) as u8
                }),
                material_asset: get_string(p, "MaterialAsset").unwrap_or_default(),
                metres_per_tile: get_f32(p, "MetersPerTile").map_or(
                    defaults.metres_per_tile,
                    |value| {
                        if value <= 0.0 { 0.0 } else { value.max(0.028) }
                    },
                ),
                roughness: get_f32(p, "Roughness").map_or(defaults.roughness, surface_override),
                metalness: get_f32(p, "Metalness").map_or(defaults.metalness, surface_override),
                channels: get_material_channels(p),
                shader: get_ref(p, "Shader"),
                surface_shader: get_string(p, "SurfaceShader").unwrap_or_default(),
                shader_params: get_string(p, "ShaderParameters")
                    .and_then(|json| serde_json::from_str(&json).ok())
                    .unwrap_or_default(),
            })
        }
        _ => unreachable!("class routed to the appearance property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::MaterialVariant(v) => {
            p.insert("BaseMaterial", PropVal::Token(u32::from(v.base_material)));
            p.insert("MaterialAsset", PropVal::String(v.material_asset.clone()));
            p.insert("MetersPerTile", PropVal::Float(v.metres_per_tile));
            p.insert("Roughness", PropVal::Float(v.roughness));
            p.insert("Metalness", PropVal::Float(v.metalness));
            fill_material_channels(p, &v.channels);
            p.insert("Shader", PropVal::Ref(v.shader));
            p.insert("SurfaceShader", PropVal::String(v.surface_shader.clone()));
            if let Ok(json) = serde_json::to_string(&v.shader_params) {
                p.insert("ShaderParameters", PropVal::String(json));
            }
        }
        Component::FaceAppearance {
            texture,
            face,
            transparency,
            metres_per_tile_u,
            metres_per_tile_v,
            tiled,
        } => {
            p.insert("Texture", PropVal::Content(texture.clone()));
            p.insert("Face", PropVal::Token(*face as u32));
            p.insert("Transparency", PropVal::Float(*transparency));
            p.insert("Tiled", PropVal::Bool(*tiled));
            p.insert("MetersPerTileU", PropVal::Float(*metres_per_tile_u));
            p.insert("MetersPerTileV", PropVal::Float(*metres_per_tile_v));
        }
        _ => unreachable!("component routed to the appearance property codec"),
    }
}

fn surface_override(value: f32) -> f32 {
    if value < 0.0 { -1.0 } else { value.min(1.0) }
}

fn get_material_channels(p: &PropMap) -> crate::materials::MaterialChannels {
    let d = crate::materials::MaterialChannels::default();
    crate::materials::MaterialChannels {
        clearcoat: get_f32(p, "Clearcoat").unwrap_or(d.clearcoat),
        clearcoat_roughness: get_f32(p, "ClearcoatRoughness").unwrap_or(d.clearcoat_roughness),
        anisotropy: get_f32(p, "Anisotropy").unwrap_or(d.anisotropy),
        anisotropy_direction: get_f32(p, "AnisotropyDirection").unwrap_or(d.anisotropy_direction),
        sheen: get_f32(p, "Sheen").unwrap_or(d.sheen),
        sheen_color: get_color(p, "SheenColor").unwrap_or(d.sheen_color),
        sheen_roughness: get_f32(p, "SheenRoughness").unwrap_or(d.sheen_roughness),
        specular_tint: get_color(p, "SpecularTint").unwrap_or(d.specular_tint),
        transmission: get_f32(p, "Transmission").unwrap_or(d.transmission),
        thickness: get_f32(p, "Thickness").unwrap_or(d.thickness),
        ior: get_f32(p, "IOR").unwrap_or(d.ior),
        subsurface: get_f32(p, "Subsurface").unwrap_or(d.subsurface),
        subsurface_color: get_color(p, "SubsurfaceColor").unwrap_or(d.subsurface_color),
        emissive_color: get_color(p, "EmissiveColor").unwrap_or(d.emissive_color),
        emissive_strength: get_f32(p, "EmissiveStrength").unwrap_or(d.emissive_strength),
        parallax_depth: get_f32(p, "ParallaxDepth").unwrap_or(d.parallax_depth),
        tiling_break: get_f32(p, "TilingBreak").unwrap_or(d.tiling_break),
        diffuse_roughness: get_f32(p, "DiffuseRoughness").unwrap_or(d.diffuse_roughness),
    }
    .clamped()
}

pub(super) fn fill_material_channels(p: &mut PropMap, c: &crate::materials::MaterialChannels) {
    p.insert("Clearcoat", PropVal::Float(c.clearcoat));
    p.insert("ClearcoatRoughness", PropVal::Float(c.clearcoat_roughness));
    p.insert("Anisotropy", PropVal::Float(c.anisotropy));
    p.insert(
        "AnisotropyDirection",
        PropVal::Float(c.anisotropy_direction),
    );
    p.insert("Sheen", PropVal::Float(c.sheen));
    p.insert("SheenColor", PropVal::Color(c.sheen_color));
    p.insert("SheenRoughness", PropVal::Float(c.sheen_roughness));
    p.insert("SpecularTint", PropVal::Color(c.specular_tint));
    p.insert("Transmission", PropVal::Float(c.transmission));
    p.insert("Thickness", PropVal::Float(c.thickness));
    p.insert("IOR", PropVal::Float(c.ior));
    p.insert("Subsurface", PropVal::Float(c.subsurface));
    p.insert("SubsurfaceColor", PropVal::Color(c.subsurface_color));
    p.insert("EmissiveColor", PropVal::Color(c.emissive_color));
    p.insert("EmissiveStrength", PropVal::Float(c.emissive_strength));
    p.insert("ParallaxDepth", PropVal::Float(c.parallax_depth));
    p.insert("TilingBreak", PropVal::Float(c.tiling_break));
    p.insert("DiffuseRoughness", PropVal::Float(c.diffuse_roughness));
}
