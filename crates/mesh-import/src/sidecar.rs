use std::path::{Path, PathBuf};

use crate::scene::{ImportedEnvironment, ImportedScene};

#[derive(Debug, Default, PartialEq)]
pub struct SceneHints {
    pub environment: Option<PathBuf>,
    pub environment_intensity: Option<f32>,
    pub emissive_scale: Option<f32>,
    pub materials: Vec<(String, String, f32)>,
}

pub fn read_pyscene(text: &str, base: &Path) -> SceneHints {
    let mut hints = SceneHints::default();
    let mut variables: std::collections::HashMap<String, String> = Default::default();
    let mut env_variable: Option<String> = None;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(path) = quoted_after(line, "EnvMap(") {
            hints.environment = crate::dependency::beside(base, path);
            if let Some((target, _)) = line.split_once('=') {
                env_variable = Some(target.trim().to_owned());
            }
            continue;
        }
        if let Some(name) = quoted_after(line, "getMaterial(")
            && let Some((target, _)) = line.split_once('=')
        {
            variables.insert(target.trim().to_owned(), name.to_owned());
            continue;
        }
        if line.contains("emissiveFactor") && line.contains("*=") {
            hints.emissive_scale = line
                .split("*=")
                .nth(1)
                .and_then(|value| value.trim().parse().ok());
            continue;
        }
        let Some((target, value)) = line.split_once('=') else {
            continue;
        };
        let target = target.trim();
        let Some((object, property)) = target.rsplit_once('.') else {
            continue;
        };
        let value = value.trim();
        let number = match value {
            "True" => Some(1.0),
            "False" => Some(0.0),
            other => other.parse::<f32>().ok(),
        };
        let Some(number) = number.filter(|value| value.is_finite()) else {
            continue;
        };
        if property == "intensity"
            && (env_variable.as_deref() == Some(object) || object.ends_with("envMap"))
        {
            hints.environment_intensity = Some(number);
        } else if let Some(material) = variables.get(object) {
            hints
                .materials
                .push((material.clone(), property.to_owned(), number));
        }
    }
    hints
}

fn quoted_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[1..];
    Some(&rest[..rest.find(quote)?])
}

pub(crate) fn apply(scene: &mut ImportedScene, model: &Path) {
    find(scene, model);
    if let Some(environment) = &mut scene.environment {
        match crate::environment::analyze(&environment.path) {
            Ok(facts) => {
                environment.sky_level = facts.sky_level;
                environment.sun = facts.sun;
            }
            Err(error) => {
                let message = format!("{error:#}");
                scene.environment = None;
                scene.warn(message);
            }
        }
    }
}

fn environment(path: PathBuf, intensity: f32, explicit: bool) -> ImportedEnvironment {
    ImportedEnvironment {
        path,
        intensity,
        explicit,
        sky_level: 1.0,
        sun: None,
    }
}

fn find(scene: &mut ImportedScene, model: &Path) {
    let Some(base) = model.parent() else {
        return;
    };
    let stem = model.file_stem().unwrap_or_default().to_string_lossy();
    let pyscene = base.join(format!("{stem}.pyscene"));
    if let Ok(text) = asterune_platform::fs::read_to_string(&pyscene) {
        let hints = read_pyscene(&text, base);
        if let Some(path) = hints
            .environment
            .filter(|path| asterune_platform::fs::is_file(path))
        {
            scene.environment = Some(environment(
                path,
                hints.environment_intensity.unwrap_or(1.0),
                true,
            ));
        }
        let mut applied = 0;
        for material in &mut scene.materials {
            for (name, property, value) in &hints.materials {
                if *name != material.name {
                    continue;
                }
                applied += 1;
                match property.as_str() {
                    "roughness" => material.roughness = value.clamp(0.0, 1.0),
                    "metallic" => material.metallic = value.clamp(0.0, 1.0),
                    "indexOfRefraction" => material.ior = value.clamp(1.0, 3.0),
                    "specularTransmission" => {
                        material.transmission = value.clamp(0.0, 1.0);
                        if material.transmission > 0.0 && material.alpha_mode != 2 {
                            material.alpha_mode = 3;
                        }
                    }
                    "doubleSided" => material.double_sided = *value != 0.0,
                    _ => applied -= 1,
                }
            }
        }
        if let Some(scale) = hints.emissive_scale {
            scene.warn(format!(
                "the scene description scales emission by {scale} for its own renderer; that \
                 was not applied"
            ));
        }
        let mut found = Vec::new();
        if scene.environment.is_some() {
            found.push("its environment map".to_owned());
        }
        if applied > 0 {
            found.push(format!("{applied} material setting(s)"));
        }
        if !found.is_empty() {
            scene.warn(format!(
                "read {}: {}",
                pyscene.file_name().unwrap_or_default().to_string_lossy(),
                found.join(", ")
            ));
        }
        if scene.environment.is_some() {
            return;
        }
    }
    for extension in ["hdr"] {
        let beside = base.join(format!("{stem}.{extension}"));
        if asterune_platform::fs::is_file(&beside) {
            scene.environment = Some(environment(beside, 1.0, true));
            return;
        }
    }
    let found: Vec<PathBuf> = asterune_platform::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("hdr"))
        })
        .collect();
    if let [only] = found.as_slice() {
        scene.environment = Some(environment(only.clone(), 1.0, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falcor_parser_skips_execution() {
        let text = r#"
# Load scene
sceneBuilder.importScene("BistroExterior.fbx")
sceneBuilder.envMap = EnvMap("sky.hdr")
sceneBuilder.envMap.intensity = 10
for m in sceneBuilder.materials:
    m.emissiveFactor *= 1000
glass = sceneBuilder.getMaterial("TransparentGlass")
glass.indexOfRefraction = 1.55
glass.doubleSided = True
glass.volumeAbsorption = float3(1, 2, 3)
"#;
        let hints = read_pyscene(text, Path::new("/scenes"));
        assert_eq!(hints.environment, Some(PathBuf::from("/scenes/sky.hdr")));
        assert_eq!(hints.environment_intensity, Some(10.0));
        assert_eq!(hints.emissive_scale, Some(1000.0));
        assert_eq!(
            hints.materials,
            [
                ("TransparentGlass".into(), "indexOfRefraction".into(), 1.55),
                ("TransparentGlass".into(), "doubleSided".into(), 1.0),
            ]
        );
    }
}
