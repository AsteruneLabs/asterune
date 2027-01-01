use super::*;

fn assets_dir(sub: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/assets")
        .join(sub)
}

fn file_stems(sub: &str, extension: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(assets_dir(sub))
        .unwrap_or_else(|error| panic!("assets/{sub} is not readable: {error}"))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|value| value == extension))
        .filter_map(|path| {
            path.file_stem()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

fn declared(table: &[(&str, &[u8])]) -> Vec<String> {
    let mut names: Vec<String> = table.iter().map(|(name, _)| (*name).to_owned()).collect();
    names.sort();
    names
}

fn icon_names_on_disk(directory: &std::path::Path, prefix: &str, names: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        let path = entry.path();
        let stem = path.file_stem().and_then(|value| value.to_str()).unwrap();
        if path.is_dir() {
            icon_names_on_disk(&path, &format!("{prefix}{stem}/"), names);
        } else if path.extension().is_some_and(|value| value == "svg") {
            names.push(format!("{prefix}{stem}"));
        }
    }
}

#[test]
fn icons_on_disk_declared() {
    let mut names: Vec<String> = icons::VECTOR_SOURCES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    names.sort();
    let mut on_disk = Vec::new();
    icon_names_on_disk(&assets_dir("icons"), "", &mut on_disk);
    on_disk.sort();
    assert_eq!(
        names, on_disk,
        "assets/icons and assets::icons::VECTOR_SOURCES have drifted apart"
    );
}

#[test]
fn engine_defaults_exclude_repository_paths() {
    const ALLOWED: &[&str] = &["render/src/render/materials/material_library.rs"];

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace crates");
    let mut offences = Vec::new();
    let mut stack = ["engine/src", "render/src", "project-assets/src"]
        .map(|dir| root.join(dir))
        .to_vec();
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory)
            .expect("the engine's own sources")
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let relative = relative.replace('\\', "/");
            let source = std::fs::read_to_string(&path).expect("a source file");
            let mut in_tests = relative.ends_with("tests.rs") || relative.contains("tests/");
            for (number, line) in source.lines().enumerate() {
                if line.trim_start().starts_with("#[cfg(test)]") {
                    in_tests = true;
                }
                if in_tests || line.trim_start().starts_with("//") {
                    continue;
                }
                let repository_path = line.contains("data-storage")
                    || (line.contains("CARGO_MANIFEST_DIR")
                        && (line.contains("env::var") || line.contains("env::var_os")));
                if repository_path && !ALLOWED.contains(&relative.as_str()) {
                    offences.push(format!("{relative}:{}: {}", number + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        offences.is_empty(),
        "an engine default is reached through the repository rather than out of the binary:\n  {}",
        offences.join("\n  ")
    );
}

#[test]
fn sounds_on_disk_declared_once() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/assets/sounds");
    let mut directories: Vec<String> = std::fs::read_dir(&root)
        .unwrap_or_else(|error| panic!("{} is not readable: {error}", root.display()))
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.file_type().ok()?.is_dir().then_some(())?;
            Some(entry.file_name().to_string_lossy().into_owned())
        })
        .collect();
    directories.sort();
    let mut on_disk: Vec<String> = Vec::new();
    for directory in &directories {
        on_disk.extend(
            file_stems(&format!("sounds/{directory}"), "ogg")
                .into_iter()
                .map(|stem| format!("{directory}/{stem}")),
        );
    }
    on_disk.sort();
    assert_eq!(
        declared(sounds::LIBRARY),
        on_disk,
        "assets/sounds and assets::sounds::LIBRARY have drifted apart"
    );
}

#[cfg(feature = "audio")]
#[test]
fn library_sounds_decode_and_are_mono() {
    for (name, bytes) in sounds::LIBRARY {
        let metadata = asterune_audio::probe_bytes(bytes)
            .unwrap_or_else(|error| panic!("{name} does not decode: {error}"));
        if sounds::is_positional(name) {
            assert_eq!(metadata.channels, 1, "{name} is positional and not mono");
        } else {
            assert!(
                (1..=2).contains(&metadata.channels),
                "{name} is {} channels; the mixer handles one or two",
                metadata.channels
            );
        }
        assert_eq!(metadata.sample_rate, 44_100, "{name} is not 44.1 kHz");
        let duration = asterune_audio::duration_of_bytes(bytes)
            .unwrap_or_else(|| panic!("{name} reports no length"));
        assert!(
            duration > 0.05,
            "{name} is {duration}s, which is not a sound"
        );
    }
}

#[cfg(feature = "audio")]
#[test]
fn character_sounds_reference_bundled_sounds() {
    let mut names = Vec::new();
    let mut rest = asterune_core_scripts::native::character_sounds::SCRIPT.source;
    while let Some(start) = rest.find("asterune://sound/") {
        rest = &rest[start + "asterune://sound/".len()..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '/' || c == '-'))
            .unwrap_or(rest.len());
        names.push(&rest[..end]);
    }
    assert!(!names.is_empty(), "no library sounds named at all");
    for name in &names {
        assert!(
            sounds::lookup(name).is_some(),
            "the CharacterSounds core script names {name}, which does not ship"
        );
    }
    assert!(
        sounds::lookup(asterune_audio::WATER_SPLASH_SOUND).is_some(),
        "the audio crate asks for {}, which does not ship",
        asterune_audio::WATER_SPLASH_SOUND
    );
    let of_water = crate::water_sounds::CUES;
    for name in of_water {
        assert!(sounds::lookup(name).is_some(), "{name} does not ship");
    }
    for pack in sounds::PACKS {
        for (name, _) in sounds::cues_in(pack) {
            assert!(
                name == asterune_audio::WATER_SPLASH_SOUND
                    || of_water.contains(&name)
                    || names.contains(&name),
                "{name} ships but nothing plays it"
            );
        }
    }
}

#[test]
fn particle_sheets_on_disk_declared() {
    assert_eq!(
        textures::particles::SHEETS.len(),
        file_stems("textures/particles", "png").len(),
        "assets/textures/particles and textures::particles::SHEETS have drifted apart"
    );
}

#[test]
fn every_input_glyph_ships() {
    for name in asterune_game_core::input_actions::GLYPH_ICONS {
        assert!(
            icons::VECTOR_SOURCES.iter().any(|(icon, _)| icon == name),
            "{name} is not in assets::icons::VECTOR_SOURCES (engine/dev/tools/glyphs/build.py)"
        );
    }
}
