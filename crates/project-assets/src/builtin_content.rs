#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinKind {
    Image,
    NormalMap,
    SurfaceMap,
    Particle,
    Cookie,
    LightProfile,
    ColorGrade,
}

impl BuiltinKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::NormalMap => "normalMap",
            Self::SurfaceMap => "surfaceMap",
            Self::Particle => "particle",
            Self::Cookie => "cookie",
            Self::LightProfile => "lightProfile",
            Self::ColorGrade => "colorGrade",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BuiltinContent {
    pub id: String,
    pub name: &'static str,
    pub kind: BuiltinKind,
}

fn entry(id: impl Into<String>, name: &'static str, kind: BuiltinKind) -> BuiltinContent {
    BuiltinContent {
        id: id.into(),
        name,
        kind,
    }
}

pub fn builtin_content() -> Vec<BuiltinContent> {
    use BuiltinKind::*;
    let mut all = Vec::new();
    for (name, label) in [
        ("puddle", "Puddle"),
        ("cracks", "Cracks"),
        ("grime", "Grime"),
        ("arrow", "Arrow"),
    ] {
        all.push(entry(format!("astasset://decals/{name}"), label, Image));
        all.push(entry(
            format!("astasset://decals/{name}-normal"),
            label,
            NormalMap,
        ));
        all.push(entry(
            format!("astasset://decals/{name}-surface"),
            label,
            SurfaceMap,
        ));
    }
    for (name, label, kind) in [
        ("tread-color", "Tread", Image),
        ("tread-normal", "Tread", NormalMap),
        ("tread-roughness", "Tread roughness", Image),
        ("tread-metalness", "Tread metalness", Image),
    ] {
        all.push(entry(format!("astasset://surfaces/{name}"), label, kind));
    }
    for (path, _) in crate::assets::textures::particles::SHEETS {
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".dds")
            .trim_end_matches("_main");
        all.push(entry(
            format!("astasset://{path}"),
            particle_label(stem),
            Particle,
        ));
    }
    for (name, label) in [
        ("window", "Window"),
        ("blinds", "Blinds"),
        ("leaves", "Leaves"),
    ] {
        all.push(entry(format!("astasset://cookies/{name}"), label, Cookie));
    }
    for (name, label) in [
        ("downlight", "Downlight"),
        ("spot-narrow", "Narrow spot"),
        ("bollard", "Bollard"),
        ("sconce", "Sconce"),
        ("wall-wash", "Wall wash"),
    ] {
        all.push(entry(format!("astasset://ies/{name}"), label, LightProfile));
    }
    for (name, label) in [
        ("warm-film", "Warm film"),
        ("teal-orange", "Teal and orange"),
    ] {
        all.push(entry(format!("astasset://luts/{name}"), label, ColorGrade));
    }
    all
}

pub fn builtin_picture(content: &str) -> Option<&'static [u8]> {
    let content = content.trim();
    crate::assets::textures::decals::builtin(content)
        .or_else(|| crate::builtin_cookie(content))
        .or_else(|| {
            content
                .strip_prefix("astasset://")
                .and_then(crate::assets::textures::particles::sheet)
        })
}

fn particle_label(stem: &str) -> &'static str {
    match stem {
        "explosion" => "Explosion",
        "fire" => "Fire",
        "smoke" => "Smoke",
        "sparkles" => "Sparkles",
        "glow" => "Glow",
        "smoke_flipbook" => "Smoke flipbook",
        "streak" => "Streak",
        "white" => "White",
        "spray" => "Water spray",
        "drops" => "Water drops",
        _ => "Particle",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_resolves_through_loader() {
        for content in builtin_content() {
            let found = match content.kind {
                BuiltinKind::Image | BuiltinKind::NormalMap | BuiltinKind::SurfaceMap => {
                    crate::assets::textures::decals::builtin(&content.id).is_some()
                }
                BuiltinKind::Particle => content
                    .id
                    .strip_prefix("astasset://")
                    .and_then(crate::assets::textures::particles::sheet)
                    .is_some(),
                BuiltinKind::Cookie => crate::builtin_cookie(&content.id).is_some(),
                BuiltinKind::LightProfile => crate::builtin_ies(&content.id).is_some(),
                BuiltinKind::ColorGrade => crate::builtin_lut(&content.id).is_some(),
            };
            assert!(found, "{} does not resolve", content.id);
            let picture = matches!(
                content.kind,
                BuiltinKind::Image
                    | BuiltinKind::NormalMap
                    | BuiltinKind::SurfaceMap
                    | BuiltinKind::Particle
                    | BuiltinKind::Cookie
            );
            assert_eq!(
                builtin_picture(&content.id).is_some(),
                picture,
                "{} is drawn in an interface exactly when it is a picture",
                content.id
            );
            assert_ne!(content.name, "Particle", "{} has no name", content.id);
        }
    }
}
