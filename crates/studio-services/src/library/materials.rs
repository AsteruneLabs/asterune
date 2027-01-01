use super::*;

pub const MAX_MAP_EDGE: u32 = 2048;

pub const MAP_ROLES: [&str; 6] = [
    "color",
    "normal",
    "roughness",
    "metalness",
    "occlusion",
    "height",
];

const ROLE_WORDS: [(&str, &[&str], &[&str]); 6] = [
    (
        "normal",
        &["normal", "normalgl", "nor", "norm", "nrm", "normals"],
        &["normal"],
    ),
    ("roughness", &["roughness", "rough", "rgh"], &["roughness"]),
    (
        "metalness",
        &["metalness", "metallic", "metal", "mtl"],
        &["metal"],
    ),
    (
        "occlusion",
        &["ao", "occlusion", "ambientocclusion", "ambient"],
        &["occlusion"],
    ),
    (
        "height",
        &["height", "displacement", "disp"],
        &["displacement"],
    ),
    (
        "color",
        &[
            "color",
            "colour",
            "albedo",
            "basecolor",
            "diffuse",
            "diff",
            "base",
            "col",
        ],
        &["albedo", "basecolor", "diffuse"],
    ),
];

const MAP_NOISE: &[&str] = &["gl", "dx", "opengl", "directx", "map", "tex", "texture"];

fn map_words(file: &Path) -> Option<Vec<String>> {
    let name = file
        .file_stem()?
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace(['-', ' ', '.'], "_");
    Some(
        name.split('_')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

fn role_of_word(word: &str) -> Option<&'static str> {
    ROLE_WORDS
        .iter()
        .find(|(_, whole, _)| whole.contains(&word))
        .or_else(|| {
            ROLE_WORDS
                .iter()
                .find(|(_, _, fragments)| fragments.iter().any(|fragment| word.contains(fragment)))
        })
        .map(|(role, _, _)| *role)
}

fn role_word(words: &[String]) -> Option<(usize, &'static str)> {
    words
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, word)| role_of_word(word).map(|role| (index, role)))
}

pub fn guess_map_role(file: &Path) -> Option<&'static str> {
    role_word(&map_words(file)?).map(|(_, role)| role)
}

pub fn map_set_stem(file: &Path) -> Option<(&'static str, String)> {
    let words = map_words(file)?;
    let (at, role) = role_word(&words)?;
    let resolution = |word: &str| {
        word.strip_suffix('k')
            .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
    };
    let stem: Vec<&str> = words[..at]
        .iter()
        .map(String::as_str)
        .filter(|word| !MAP_NOISE.contains(word) && !resolution(word))
        .collect();
    Some((role, stem.join("_")))
}

pub fn guess_material_maps(files: &[PathBuf]) -> BTreeMap<&'static str, PathBuf> {
    let mut maps = BTreeMap::new();
    for file in files {
        if let Some(role) = guess_map_role(file) {
            maps.entry(role).or_insert_with(|| file.clone());
        }
    }
    if !maps.contains_key("color") {
        let unclaimed: Vec<&PathBuf> = files
            .iter()
            .filter(|file| !maps.values().any(|claimed| claimed == *file))
            .collect();
        if unclaimed.len() == 1 {
            maps.insert("color", unclaimed[0].clone());
        }
    }
    maps
}

#[derive(Clone, Debug)]
pub struct MaterialRequest {
    pub name: String,
    pub folder: Vec<String>,
    pub base: String,
    pub maps: BTreeMap<String, Prepared>,
    pub tuning: MaterialTuning,
}

pub fn prepare_map(source: &Path) -> Result<Prepared> {
    let bytes = read_source(source)?;
    let name = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut prepared = prepare_image(&bytes, &name, source, &extension, MAX_MAP_EDGE)?;
    if prepared.extension != "png" {
        let image = decode_source_image(&prepared.bytes, "jpg")?.0.to_rgba8();
        let mut out = Vec::new();
        use image::ImageEncoder as _;
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        prepared.size = Some((image.width(), image.height()));
        prepared.bytes = out;
        prepared.extension = "png";
    }
    Ok(prepared)
}

pub fn import_material(
    root: &Path,
    request: &MaterialRequest,
    conflict: Conflict,
) -> Result<Imported> {
    for (role, prepared) in &request.maps {
        if !MAP_ROLES.contains(&role.as_str()) {
            bail!(
                "{}",
                tr!(
                    "materials.errors.invalid_material_map_role_valid_maps_value",
                    role = role,
                    value = MAP_ROLES.join(", ")
                )
            );
        }
        if prepared.kind != AssetKind::Image {
            bail!(
                "{}",
                tr!("materials.errors.role_map_must_image", role = role)
            );
        }
    }
    if !request.maps.contains_key("color") {
        bail!("{}", tr!("materials.labels.material_colour_map_required"));
    }
    if !MATERIALS.iter().any(|(name, _)| *name == request.base) || request.base == "Air" {
        bail!(
            "{}",
            tr!(
                "materials.errors.invalid_material_base",
                base = request.base
            )
        );
    }
    let existing = assets::count_materials(root, MAX_MATERIALS + 1);
    let converted: Vec<(String, Prepared)> = request
        .maps
        .iter()
        .map(|(role, prepared)| (role.clone(), prepared.clone()))
        .collect();

    let stem = assets::sanitize_name(&request.name);
    let parent = ensure_folder(root, &request.folder)?;
    let (directory_name, replaced) = match (conflict, taken(&parent, &stem)) {
        (Conflict::Replace, Some(existing))
            if asterune_platform::fs::symlink_metadata(
                parent.join(&existing).join(assets::MATERIAL_FILE),
            )
            .is_ok_and(|metadata| metadata.is_file()) =>
        {
            (existing, true)
        }
        _ => (free_name(&parent, &stem, None), false),
    };
    if !replaced && existing >= MAX_MATERIALS {
        bail!(
            "{}",
            tr!(
                "materials.messages.project_material_limit_max_materials",
                MAX_MATERIALS = MAX_MATERIALS
            )
        );
    }
    let folder_refs: Vec<&str> = request.folder.iter().map(String::as_str).collect();
    let path = AssetPath::new(AssetKind::Material, &folder_refs, &directory_name)
        .map_err(|error| anyhow!("{error}"))?;

    let staging = parent.join(format!(".import-{}.tmp", new_id()));
    asterune_platform::fs::create_dir(&staging).with_context(|| {
        tr!(
            "materials.errors.failed_create_staging",
            staging = staging.display().to_string()
        )
    })?;
    let built = (|| -> Result<MaterialAsset> {
        let mut maps = MaterialMaps::default();
        for (role, prepared) in &converted {
            let file = format!("{role}.png");
            asterune_platform::fs::write(staging.join(&file), &prepared.bytes)?;
            match role.as_str() {
                "color" => maps.color = file,
                "normal" => maps.normal = Some(file),
                "roughness" => maps.roughness = Some(file),
                "metalness" => maps.metalness = Some(file),
                "occlusion" => maps.occlusion = Some(file),
                "height" => maps.height = Some(file),
                _ => unreachable!("roles were checked above"),
            }
        }
        let asset = MaterialAsset {
            format: 1,
            base: request.base.clone(),
            maps,
            tuning: request.tuning.clamped(),
            unknown: Vec::new(),
        };
        asset.write(&staging).map_err(|error| anyhow!("{error}"))?;
        Ok(asset)
    })();
    if let Err(error) = built {
        let _ = asterune_platform::fs::remove_dir_all(&staging);
        return Err(error);
    }

    let staged_root = tempfile_root(&staging, &path)?;
    let compiled = project_assets::compile_material(&staged_root.0, &staged_root.1);
    staged_root.cleanup();
    if let Err(error) = compiled {
        let _ = asterune_platform::fs::remove_dir_all(&staging);
        return Err(anyhow!(
            "{}",
            tr!(
                "materials.errors.failed_load_material_error",
                error = format!("{:#}", error)
            )
        ));
    }

    let destination = path.join(root);
    let mut transaction = match AssetIndex::begin(root) {
        Ok(transaction) => transaction,
        Err(error) => {
            let _ = asterune_platform::fs::remove_dir_all(&staging);
            return Err(anyhow!("{error}"));
        }
    };
    let backup = match Backup::take(&destination) {
        Ok(backup) => backup,
        Err(error) => {
            let _ = asterune_platform::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let relative = path.relative();
    let previous = transaction
        .index()
        .assets
        .get(&relative)
        .cloned()
        .filter(|_| replaced);
    let id = relative.clone();
    let committed = asterune_platform::fs::rename(&staging, &destination)
        .map_err(anyhow::Error::from)
        .and_then(|()| {
            transaction.index_mut().adopt(
                relative,
                IndexEntry {
                    source: color_source_name(request),
                    remote: previous.and_then(|entry| entry.remote),
                },
            );
            transaction.commit().map_err(|error| anyhow!("{error}"))
        });
    if let Err(error) = committed {
        let error = failed(error, backup);
        let _ = asterune_platform::fs::remove_dir_all(&staging);
        return Err(error);
    }
    backup.forget();
    assets::bump_library_generation();
    let bytes = converted
        .iter()
        .map(|(_, prepared)| prepared.bytes.len() as u64)
        .sum();
    let notes = converted
        .iter()
        .flat_map(|(role, prepared)| {
            prepared
                .notes
                .iter()
                .map(move |note| tr!("materials.messages.role_map_note", role = role, note = note))
        })
        .collect();
    Ok(Imported {
        path,
        id,
        bytes,
        replaced,
        notes,
    })
}

pub(super) fn color_source_name(request: &MaterialRequest) -> String {
    request
        .maps
        .get("color")
        .map(|prepared| prepared.source.clone())
        .unwrap_or_default()
}

pub(super) struct StagedRoot(PathBuf, AssetPath, PathBuf);

impl StagedRoot {
    fn cleanup(self) {
        let _ = asterune_platform::fs::remove_dir_all(&self.2);
    }
}

pub(super) fn tempfile_root(staging: &Path, path: &AssetPath) -> Result<StagedRoot> {
    let root =
        asterune_platform::fs::temp_dir().join(format!("asterune-material-check-{}", new_id()));
    let directory = path.join(&root);
    asterune_platform::fs::create_dir_all(&directory)?;
    for entry in asterune_platform::fs::read_dir(staging)? {
        let entry = entry?;
        asterune_platform::fs::copy(entry.path(), directory.join(entry.file_name()))?;
    }
    Ok(StagedRoot(root.clone(), path.clone(), root))
}

pub fn tune_material(
    root: &Path,
    path: &AssetPath,
    base: Option<&str>,
    tuning: MaterialTuning,
) -> Result<()> {
    if path.kind() != AssetKind::Material {
        bail!(
            "{}",
            tr!(
                "materials.errors.path_not_material",
                path = path.to_string()
            )
        );
    }
    let directory = assets::resolve(root, path).map_err(|error| anyhow!("{error}"))?;
    let mut asset = MaterialAsset::read(&directory).map_err(|error| anyhow!("{error}"))?;
    if let Some(base) = base {
        asset.base = base.to_owned();
    }
    asset.tuning = tuning.clamped();
    asset.validate().map_err(|error| anyhow!("{error}"))?;
    let json = asset.to_json().map_err(|error| anyhow!("{error}"))?;

    let file = directory.join(assets::MATERIAL_FILE);
    let backup = Backup::take(&file)?;
    let committed = write_atomically(&file, json.as_bytes());
    if let Err(error) = committed {
        return Err(failed(error, backup));
    }
    backup.forget();
    assets::bump_library_generation();
    Ok(())
}
