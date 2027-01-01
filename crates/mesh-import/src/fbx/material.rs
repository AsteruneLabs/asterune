use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rayon::prelude::*;

use super::document::{Document, Object, Properties};
use super::tree::Prop;
use crate::scene::ImportedMaterial;
use crate::texture::ImportedTexture;

pub(super) struct Materials {
    pub materials: Vec<ImportedMaterial>,
    pub uv_sets: Vec<Option<String>>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Role {
    Color,
    Normal,
    Specular,
    Metalness,
    Roughness,
    Emissive,
    Occlusion,
    Opacity,
}

fn role(property: &str) -> Option<Role> {
    let lower = property.to_ascii_lowercase();
    let name = lower.rsplit('|').next().unwrap_or(&lower);
    Some(match name {
        "diffusecolor" | "basecolor" | "base_color" | "base_color_map" | "tex_color_map"
        | "diffuse" | "albedo" => Role::Color,
        "normalmap" | "normalcamera" | "tex_normal_map" | "normal" | "bump" | "bump_map"
        | "bumpfactor" => Role::Normal,
        "specularcolor" | "specularfactor" | "specular" => Role::Specular,
        "metalness" | "metallic" | "tex_metallic_map" | "metalness_map" | "reflectionfactor" => {
            Role::Metalness
        }
        "specularroughness" | "roughness" | "tex_roughness_map" | "roughness_map" => {
            Role::Roughness
        }
        "emissivecolor" | "emissivefactor" | "emissioncolor" | "tex_emissive_map"
        | "emission_map" | "emissive" => Role::Emissive,
        "tex_ao_map" | "ao" | "occlusion" | "ambientocclusion" => Role::Occlusion,
        "transparentcolor" | "transparencyfactor" | "opacity" | "cutout_opacity" => Role::Opacity,
        _ => return None,
    })
}

struct TextureRef {
    source: Source,
    uv_set: Option<String>,
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Source {
    File(PathBuf),
    Embedded(i64),
}

pub(super) fn read_all(
    document: &Document<'_, '_>,
    objects: &[&Object<'_, '_>],
    base: Option<&Path>,
) -> Materials {
    let mut warnings = Vec::new();
    let finder = Finder::new(base);
    let mut embedded: HashMap<i64, &[u8]> = HashMap::new();
    let mut slots: Vec<HashMap<Role, TextureRef>> = Vec::with_capacity(objects.len());
    let mut missing: Vec<String> = Vec::new();
    for material in objects {
        let mut found = HashMap::new();
        for (link, texture) in document.children_of(material.id) {
            if !matches!(texture.class, "Texture" | "LayeredTexture") {
                continue;
            }
            let Some(role) = link.property.and_then(role) else {
                continue;
            };
            let texture = if texture.class == "LayeredTexture" {
                warnings.push(format!(
                    "'{}' has layered textures; only the first layer is imported",
                    material.name
                ));
                match document
                    .children_of(texture.id)
                    .find(|(_, child)| child.class == "Texture")
                {
                    Some((_, child)) => child,
                    None => continue,
                }
            } else {
                texture
            };
            let props = document.properties(texture);
            let video = document
                .children_of(texture.id)
                .map(|(_, child)| child)
                .find(|child| child.class == "Video");
            let names = [
                video.and_then(|video| super::text(video.node, "RelativeFilename")),
                super::text(texture.node, "RelativeFilename"),
                video.and_then(|video| super::text(video.node, "Filename")),
                super::text(texture.node, "FileName"),
                props.text("FileName"),
                video.and_then(|video| document.properties(video).text("Path")),
            ];
            let content = video.and_then(|video| {
                video
                    .node
                    .value("Content")
                    .and_then(Prop::as_bytes)
                    .filter(|bytes| bytes.len() > 16)
            });
            let source = match (content, video) {
                (Some(bytes), Some(video)) => {
                    embedded.insert(video.id, bytes);
                    Some(Source::Embedded(video.id))
                }
                _ => names
                    .iter()
                    .flatten()
                    .find_map(|name| finder.find(name))
                    .map(Source::File),
            };
            let Some(source) = source else {
                if let Some(name) = names.iter().flatten().next() {
                    missing.push(file_name(name).to_owned());
                }
                continue;
            };
            found.entry(role).or_insert(TextureRef {
                source,
                uv_set: props
                    .text("UVSet")
                    .map(str::to_owned)
                    .filter(|s| !s.is_empty()),
            });
        }
        slots.push(found);
    }
    if !missing.is_empty() {
        missing.sort();
        missing.dedup();
        let shown: Vec<_> = missing.iter().take(5).cloned().collect();
        warnings.push(format!(
            "{} texture file(s) were not found beside the model ({}{})",
            missing.len(),
            shown.join(", "),
            if missing.len() > shown.len() {
                ", …"
            } else {
                ""
            }
        ));
    }

    let mut sources: Vec<Source> = slots
        .iter()
        .flat_map(|slots| slots.values().map(|texture| texture.source.clone()))
        .collect();
    sources.sort();
    sources.dedup();
    let loaded: Vec<(Source, Result<ImportedTexture, String>)> = sources
        .into_par_iter()
        .map(|source| {
            let result = match &source {
                Source::File(path) => crate::dependency::read(path)
                    .and_then(|bytes| {
                        ImportedTexture::read(bytes, file_name(&path.to_string_lossy()))
                    })
                    .map_err(|error| format!("{error:#}")),
                Source::Embedded(id) => ImportedTexture::read(
                    embedded
                        .get(id)
                        .map(|bytes| bytes.to_vec())
                        .unwrap_or_default(),
                    format!("embedded-{id}"),
                )
                .map_err(|error| format!("{error:#}")),
            };
            (source, result)
        })
        .collect();
    let mut textures: HashMap<Source, ImportedTexture> = HashMap::new();
    for (source, result) in loaded {
        match result {
            Ok(texture) => {
                textures.insert(source, texture);
            }
            Err(error) => warnings.push(error),
        }
    }

    let mut wanted: HashMap<(Source, Role), ()> = HashMap::new();
    for slots in &slots {
        for (role, texture) in slots {
            if textures.contains_key(&texture.source) {
                wanted.insert((texture.source.clone(), *role), ());
            }
        }
    }
    let facts: HashMap<(Source, Role), Facts> = wanted
        .into_keys()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|(source, role)| {
            let facts = Facts::read(&textures[&source], role)?;
            Some(((source, role), facts))
        })
        .collect();

    let (mut green_down, mut green_up) = (0usize, 0usize);
    for ((_, role), facts) in &facts {
        if *role == Role::Normal && facts.is_normal_map {
            match facts.green {
                Some(score) if score > 0.1 => green_down += 1,
                Some(score) if score < -0.1 => green_up += 1,
                _ => {}
            }
        }
    }
    let flip_normals = green_down >= 2 * green_up.max(1);
    if flip_normals {
        warnings.push(format!(
            "normal maps are DirectX-convention (green down; {green_down} of {} agree) and were \
             flipped for the renderer",
            green_down + green_up
        ));
    }
    let mut flipped: HashMap<Source, ImportedTexture> = HashMap::new();
    if flip_normals {
        let normals: Vec<Source> = slots
            .iter()
            .filter_map(|slots| slots.get(&Role::Normal))
            .map(|texture| texture.source.clone())
            .filter(|source| textures.contains_key(source))
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        let made: Vec<(Source, Result<ImportedTexture, String>)> = normals
            .into_par_iter()
            .map(|source| {
                let result = textures[&source]
                    .with_green_flipped()
                    .map_err(|error| format!("{error:#}"));
                (source, result)
            })
            .collect();
        for (source, result) in made {
            match result {
                Ok(texture) => {
                    flipped.insert(source, texture);
                }
                Err(error) => warnings.push(error),
            }
        }
    }

    let (mut packed_votes, mut specular_votes) = (0usize, 0usize);
    for ((_, role), facts) in &facts {
        if *role == Role::Specular {
            specular_votes += 1;
            packed_votes += usize::from(facts.is_packed_surface());
        }
    }
    let all_packed = specular_votes > 0 && packed_votes * 4 >= specular_votes * 3;
    let mut materials = Vec::with_capacity(objects.len());
    let mut uv_sets = Vec::with_capacity(objects.len());
    let mut packed = 0usize;
    let mut heights = 0usize;
    for (material, slots) in objects.iter().zip(&slots) {
        let props = document.properties(material);
        let texture = |role: Role| -> Option<(ImportedTexture, Option<&Facts>)> {
            let reference = slots.get(&role)?;
            let picture = if role == Role::Normal {
                flipped
                    .get(&reference.source)
                    .or_else(|| textures.get(&reference.source))
            } else {
                textures.get(&reference.source)
            }?;
            Some((
                picture.clone(),
                facts.get(&(reference.source.clone(), role)),
            ))
        };
        let mut out = phong(material.name, &props);
        if let Some((colour, colour_facts)) = texture(Role::Color) {
            if let Some(facts) = colour_facts {
                out.texture_average = Some(facts.mean);
                match facts.alpha_use(material.name) {
                    AlphaUse::None => {}
                    AlphaUse::Mask => out.alpha_mode = 2,
                    AlphaUse::Blend => out.alpha_mode = 3,
                }
            }
            out.texture_name = Some(colour.name.clone());
            out.color_texture = Some(colour);
        }
        if let Some((normal, normal_facts)) = texture(Role::Normal) {
            if normal_facts.is_none_or(|facts| facts.is_normal_map) {
                out.normal_texture = Some(normal);
            } else {
                heights += 1;
            }
        }
        if let Some((specular, specular_facts)) = texture(Role::Specular)
            && (all_packed || specular_facts.is_some_and(Facts::is_packed_surface))
        {
            if specular_facts.is_some_and(|facts| facts.mean[0] > 0.05) {
                out.occlusion_texture = Some(specular.clone());
            }
            out.metallic_roughness_texture = Some(specular);
            out.roughness = 1.0;
            out.metallic = 1.0;
            packed += 1;
        }
        if let Some((metal, _)) = texture(Role::Metalness) {
            out.metalness_texture = Some(metal);
            out.metallic = 1.0;
        }
        if let Some((rough, _)) = texture(Role::Roughness) {
            out.roughness_texture = Some(rough);
            out.roughness = 1.0;
        }
        if let Some((occlusion, _)) = texture(Role::Occlusion) {
            out.occlusion_texture = out.occlusion_texture.take().or(Some(occlusion));
        }
        if let Some((emissive, emissive_facts)) = texture(Role::Emissive) {
            out.emissive_average = emissive_facts.map(|facts| {
                let mean = facts.linear_mean;
                std::array::from_fn(|lane| mean[lane] * out.emissive[lane])
            });
            out.emissive_texture = Some(emissive);
        } else if out.emissive.iter().any(|channel| *channel > 0.0) {
            out.emissive_average = Some(out.emissive);
        }
        if slots.contains_key(&Role::Opacity)
            && slots.get(&Role::Opacity).map(|t| &t.source)
                != slots.get(&Role::Color).map(|t| &t.source)
        {
            warnings.push(format!(
                "'{}' has a separate opacity map, which is not imported; its colour map's alpha is \
                 used instead",
                material.name
            ));
        }
        name_hints(&mut out);
        uv_sets.push(
            slots
                .get(&Role::Color)
                .or_else(|| {
                    [
                        Role::Normal,
                        Role::Specular,
                        Role::Roughness,
                        Role::Metalness,
                        Role::Emissive,
                        Role::Occlusion,
                    ]
                    .into_iter()
                    .find_map(|role| slots.get(&role))
                })
                .and_then(|texture| texture.uv_set.clone()),
        );
        materials.push(out);
    }
    if packed > 0 {
        warnings.push(format!(
            "{packed} specular map(s) hold occlusion, roughness and metalness (R, G, B) and were \
             read as such"
        ));
    }
    if heights > 0 {
        warnings.push(format!(
            "{heights} bump/height map(s) skipped; only normal maps are supported"
        ));
    }
    Materials {
        materials,
        uv_sets,
        warnings,
    }
}

fn phong(name: &str, props: &Properties<'_, '_, '_>) -> ImportedMaterial {
    use glam::DVec3;
    let diffuse = props.vec3_or(
        "BaseColor",
        props.vec3_or("DiffuseColor", props.vec3_or("Diffuse", DVec3::splat(0.8))),
    );
    let factor = props.f64_or("DiffuseFactor", 1.0);
    let colour = (diffuse * factor).clamp(DVec3::ZERO, DVec3::ONE);
    let opacity = match props.f64("Opacity") {
        Some(opacity) => opacity,
        None => {
            let transparent = props.vec3_or("TransparentColor", DVec3::ZERO);
            let amount = (transparent.x + transparent.y + transparent.z) / 3.0;
            1.0 - props.f64_or("TransparencyFactor", 0.0) * amount
        }
    }
    .clamp(0.0, 1.0);
    let shininess = props
        .f64("ShininessExponent")
        .or_else(|| props.f64("Shininess"))
        .unwrap_or(20.0)
        .max(0.0);
    let emissive =
        props.vec3_or("EmissiveColor", DVec3::ZERO) * props.f64_or("EmissiveFactor", 1.0);
    let roughness = props
        .f64("Roughness")
        .or_else(|| props.f64("roughness"))
        .unwrap_or_else(|| (2.0 / (shininess + 2.0)).sqrt());
    let metallic = props
        .f64("Metalness")
        .or_else(|| props.f64("Metallic"))
        .or_else(|| props.f64("metalness"))
        .or_else(|| props.f64("metallic"))
        .unwrap_or(0.0);
    ImportedMaterial {
        name: name.to_owned(),
        base_color: [
            colour.x as f32,
            colour.y as f32,
            colour.z as f32,
            opacity as f32,
        ],
        metallic: metallic.clamp(0.0, 1.0) as f32,
        roughness: roughness.clamp(0.04, 1.0) as f32,
        emissive: emissive.max(DVec3::ZERO).as_vec3().to_array(),
        alpha_mode: if opacity < 0.999 { 3 } else { 1 },
        double_sided: props.int("DoubleSided").unwrap_or(0) != 0,
        ..Default::default()
    }
}

fn name_hints(material: &mut ImportedMaterial) {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for c in material.name.chars() {
        let boundary = !c.is_alphanumeric() || (c.is_uppercase() && previous_lower);
        if boundary && !word.is_empty() {
            words.push(std::mem::take(&mut word).to_ascii_lowercase());
        }
        if c.is_alphanumeric() {
            word.push(c);
        }
        previous_lower = c.is_lowercase();
    }
    if !word.is_empty() {
        words.push(word.to_ascii_lowercase());
    }
    let has = |wanted: &[&str]| words.iter().any(|word| wanted.contains(&word.as_str()));
    let lower = material.name.to_ascii_lowercase();
    if lower.contains("doublesided") || lower.contains("double_sided") || has(&["2sided"]) {
        material.double_sided = true;
    }
    let foliage = has(&[
        "foliage", "leaf", "leaves", "ivy", "hedge", "hedges", "grass", "flowers",
    ]);
    if has(&["masked", "cutout"]) || (foliage && material.alpha_mode == 3) {
        material.alpha_mode = 2;
    }
    if foliage && material.alpha_mode == 2 {
        material.double_sided = true;
    }
    let liquid = has(&["water", "wine", "beer", "liquid", "ice"]) && !has(&["bottle"]);
    let glass = has(&["glass"]) && !has(&["frosted"]);
    if (glass || liquid) && material.alpha_mode != 2 {
        material.transmission = 1.0;
        material.ior = if liquid { 1.33 } else { 1.5 };
        material.roughness = material.roughness.min(0.1);
        material.metallic = 0.0;
        material.double_sided = true;
        material.alpha_mode = 3;
    }
}

#[derive(Clone, Debug)]
struct Facts {
    mean: [f32; 4],
    linear_mean: [f32; 3],
    spread: f32,
    transparent: f32,
    partial: f32,
    is_normal_map: bool,
    green: Option<f32>,
}

enum AlphaUse {
    None,
    Mask,
    Blend,
}

impl Facts {
    const SIDE: u32 = 128;

    fn read(texture: &ImportedTexture, role: Role) -> Option<Self> {
        let image = texture.sample(Self::SIDE)?;
        let count = (image.width() * image.height()).max(1) as f32;
        let mut sum = [0f64; 4];
        let mut linear = [0f64; 3];
        let mut spread = 0f64;
        let (mut transparent, mut partial) = (0usize, 0usize);
        for pixel in image.pixels() {
            let [r, g, b, a] = pixel.0.map(|v| f32::from(v) / 255.0);
            for (lane, value) in [r, g, b, a].into_iter().enumerate() {
                sum[lane] += f64::from(value);
            }
            for (lane, value) in [r, g, b].into_iter().enumerate() {
                linear[lane] += f64::from(srgb_to_linear(value));
            }
            spread += f64::from((r - g).abs() + (g - b).abs());
            if a < 0.5 {
                transparent += 1;
            }
            if (0.1..0.9).contains(&a) {
                partial += 1;
            }
        }
        let mean = sum.map(|value| (value / f64::from(count)) as f32);
        let spread_mean = (spread / f64::from(count)) as f32;
        let is_normal_map = role != Role::Normal || spread_mean > 0.08;
        let green = (role == Role::Normal && is_normal_map).then(|| green_direction(&image));
        Some(Self {
            mean,
            linear_mean: linear.map(|value| (value / f64::from(count)) as f32),
            spread: (spread / f64::from(count)) as f32,
            transparent: transparent as f32 / count,
            partial: partial as f32 / count,
            is_normal_map,
            green: green.flatten(),
        })
    }

    fn is_packed_surface(&self) -> bool {
        let [r, g, b, _] = self.mean;
        self.spread > 0.12 || (r - g).abs() + (g - b).abs() > 0.15
    }

    fn alpha_use(&self, name: &str) -> AlphaUse {
        if self.transparent < 0.002 && self.partial < 0.01 {
            return AlphaUse::None;
        }
        let lower = name.to_ascii_lowercase();
        if lower.contains("glass") && !lower.contains("masked") {
            return AlphaUse::Blend;
        }
        if self.partial < (self.transparent + 0.02) * 0.6 {
            AlphaUse::Mask
        } else {
            AlphaUse::Blend
        }
    }
}

fn green_direction(image: &image::RgbaImage) -> Option<f32> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width < 8 || height < 8 {
        return None;
    }
    let raw = image.as_raw();
    let at =
        |x: usize, y: usize, lane: usize| f32::from(raw[(y * width + x) * 4 + lane]) / 127.5 - 1.0;
    let (mut cross, mut xx, mut yy) = (0f64, 0f64, 0f64);
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let dx_dy = at(x, y + 1, 0) - at(x, y - 1, 0);
            let dy_dx = at(x + 1, y, 1) - at(x - 1, y, 1);
            cross += f64::from(dx_dy * dy_dx);
            xx += f64::from(dx_dy * dx_dy);
            yy += f64::from(dy_dx * dy_dx);
        }
    }
    let norm = (xx * yy).sqrt();
    (norm > 1e-6).then_some((cross / norm) as f32)
}

pub(super) fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

struct Finder {
    base: Option<PathBuf>,
    index: OnceLock<HashMap<String, PathBuf>>,
}

impl Finder {
    fn new(base: Option<&Path>) -> Self {
        Self {
            base: base.map(Path::to_path_buf),
            index: OnceLock::new(),
        }
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        let base = self.base.as_deref()?;
        if let Some(path) = crate::dependency::beside(base, name)
            .filter(|path| asterune_platform::fs::is_file(path))
        {
            return Some(path);
        }
        let file = file_name(name);
        if file.is_empty() {
            return None;
        }
        let index = self.index.get_or_init(|| {
            let mut index = HashMap::new();
            walk(base, 0, &mut index);
            index
        });
        index.get(&file.to_ascii_lowercase()).cloned()
    }
}

fn walk(directory: &Path, depth: usize, index: &mut HashMap<String, PathBuf>) {
    let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
        return;
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth < 3 {
            folders.push(path);
        } else if kind.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            index.entry(name).or_insert(path);
        }
    }
    for folder in folders {
        walk(&folder, depth + 1, index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_greyscale_bump_maps_are_not_normals() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 220, 220, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let texture = ImportedTexture::read(bytes.into_inner(), "height.png").unwrap();
        assert!(!Facts::read(&texture, Role::Normal).unwrap().is_normal_map);
    }

    #[test]
    fn explicit_mask_names_do_not_require_decodable_alpha() {
        let mut material = ImportedMaterial {
            name: "Window_Masked_DoubleSided".into(),
            ..Default::default()
        };
        name_hints(&mut material);
        assert_eq!(material.alpha_mode, 2);
        assert!(material.double_sided);
        assert_eq!(material.transmission, 0.0);
    }

    #[test]
    fn clear_glass_keeps_coverage_for_physical_transmission() {
        let mut material = ImportedMaterial {
            name: "TransparentGlass".into(),
            ..Default::default()
        };
        name_hints(&mut material);
        assert_eq!(material.transmission, 1.0);
        assert_eq!(material.alpha_mode, 3);
        assert_eq!(
            material.base_color[3], 1.0,
            "transmission handles the light through the pane"
        );
    }
}
