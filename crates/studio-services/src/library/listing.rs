use super::*;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub kind: AssetKind,
    pub path: String,
    pub content_id: String,
    pub name: String,
    pub stem: String,
    pub folder: String,
    pub bytes: u64,
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// A 3D texture's slices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuning: Option<MaterialTuning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What is wrong with one that can be used all the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Which maps a material carries, in shading order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexProblem {
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub root: String,
    pub assets: Vec<Listed>,
    pub folders: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub styles: BTreeMap<String, FolderStyle>,
    pub skipped: Vec<(String, String)>,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partial: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<(String, String)>,
    pub materials: usize,
    pub max_materials: usize,
    pub bases: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_problem: Option<IndexProblem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entry_problems: Vec<(String, String)>,
}

pub(super) fn reconcile(
    root: &Path,
    library: &assets::Library,
) -> Result<(AssetIndex, Vec<assets::EntryProblem>)> {
    let mut change = AssetIndex::begin(root).map_err(|error| anyhow!("{error}"))?;
    let problems = change.problems().to_vec();
    let before = change.index().clone();
    if library.completeness.is_authoritative() {
        let present: BTreeSet<String> = library
            .assets
            .iter()
            .map(|found| found.path.relative())
            .collect();
        change
            .index_mut()
            .assets
            .retain(|key, _| present.contains(key));
    }
    let index = change.index().clone();
    if index != before && asterune_platform::fs::is_dir(root) {
        change.commit().map_err(|error| anyhow!("{error}"))?;
    }
    Ok((index, problems))
}

pub fn list(root: &Path) -> Listing {
    let library = assets::scan(root);
    let (_index, problem, entry_problems) = match reconcile(root, &library) {
        Ok((index, problems)) => (index, None, problems),
        Err(error) => (
            AssetIndex::default(),
            Some(IndexProblem {
                reason: format!("{error:#}"),
            }),
            Vec::new(),
        ),
    };
    let files: Vec<PathBuf> = library
        .assets
        .iter()
        .map(|found| found.path.join(root))
        .collect();
    let stamps: Vec<Option<(u64, asterune_platform::time::SystemTime)>> =
        files.iter().map(|file| file_stamp(file)).collect();
    let mut assets = library
        .assets
        .iter()
        .zip(&stamps)
        .map(|(found, stamp)| {
            let path = &found.path;
            Listed {
                kind: path.kind(),
                path: path.relative(),
                content_id: path.content_id(),
                name: path.name().to_owned(),
                stem: path.stem().to_owned(),
                folder: path.folder(),
                bytes: found.bytes,
                id: Some(path.relative()),
                width: None,
                height: None,
                depth: None,
                base: None,
                tuning: None,
                problem: None,
                warning: None,
                maps: Vec::new(),
                seconds: None,
                channels: None,
                sample_rate: None,
                modified: stamp
                    .and_then(|(_, changed)| {
                        changed
                            .duration_since(asterune_platform::time::UNIX_EPOCH)
                            .ok()
                    })
                    .map(|elapsed| elapsed.as_secs()),
            }
        })
        .collect::<Vec<_>>();
    let mut wanted: Vec<usize> = Vec::new();
    let mut probed: Vec<Option<Probed>> = vec![None; assets.len()];
    {
        let cache = PROBES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (index, listed) in assets.iter().enumerate() {
            if listed.kind == AssetKind::Material {
                wanted.push(index);
                continue;
            }
            match stamps[index].and_then(|stamp| cache.get(&(files[index].clone(), stamp))) {
                Some(found) => probed[index] = Some(found.clone()),
                None => wanted.push(index),
            }
        }
    }
    let workers = asterune_platform::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .clamp(1, 8)
        .min(wanted.len().max(1));
    let chunk = wanted.len().div_ceil(workers).max(1);
    let fresh: Vec<(usize, Probed)> = asterune_platform::thread::scope(|scope| {
        let handles: Vec<_> = wanted
            .chunks(chunk)
            .map(|indices| {
                let library = &library;
                scope.spawn(move || {
                    indices
                        .iter()
                        .map(|&index| (index, probe(root, &library.assets[index].path)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    {
        let mut cache = PROBES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() > MAX_PROBES {
            cache.clear();
        }
        for (index, found) in fresh {
            if assets[index].kind != AssetKind::Material
                && let Some(stamp) = stamps[index]
            {
                cache.insert((files[index].clone(), stamp), found.clone());
            }
            probed[index] = Some(found);
        }
    }
    for (listed, found) in assets.iter_mut().zip(probed) {
        if let Some(found) = found {
            found.fill(listed);
        }
    }
    Listing {
        root: root.display().to_string(),
        materials: assets
            .iter()
            .filter(|asset| asset.kind == AssetKind::Material)
            .count(),
        max_materials: MAX_MATERIALS,
        bases: MATERIALS
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| *name != "Air")
            .collect(),
        assets,
        styles: library
            .folders
            .iter()
            .filter_map(|folder| {
                folder_style(&root.join(folder)).map(|style| (folder.clone(), style))
            })
            .collect(),
        folders: library.folders,
        skipped: library
            .skipped
            .into_iter()
            .map(|skipped| (skipped.path, skipped.reason))
            .collect(),
        truncated: !library.completeness.is_authoritative(),
        partial: library.completeness.reasons().to_vec(),
        conflicts: library
            .conflicts
            .into_iter()
            .map(|conflict| (conflict.path, conflict.reason))
            .collect(),
        index_problem: problem,
        entry_problems: entry_problems
            .into_iter()
            .map(|problem| (problem.path, problem.reason))
            .collect(),
    }
}

const MAX_PROBES: usize = 16_384;

type ProbeKey = (PathBuf, (u64, asterune_platform::time::SystemTime));

static PROBES: std::sync::LazyLock<std::sync::Mutex<HashMap<ProbeKey, Probed>>> =
    std::sync::LazyLock::new(Default::default);

fn file_stamp(file: &Path) -> Option<(u64, asterune_platform::time::SystemTime)> {
    let metadata = asterune_platform::fs::metadata(file).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

#[derive(Clone, Default)]
struct Probed {
    width: Option<u32>,
    height: Option<u32>,
    depth: Option<u32>,
    base: Option<String>,
    tuning: Option<MaterialTuning>,
    maps: Vec<&'static str>,
    seconds: Option<f64>,
    channels: Option<u16>,
    sample_rate: Option<u32>,
    problem: Option<String>,
    warning: Option<String>,
}

impl Probed {
    fn fill(self, listed: &mut Listed) {
        listed.width = self.width;
        listed.height = self.height;
        listed.depth = self.depth;
        listed.base = self.base;
        listed.tuning = self.tuning;
        listed.maps = self.maps;
        listed.seconds = self.seconds;
        listed.channels = self.channels;
        listed.sample_rate = self.sample_rate;
        listed.problem = self.problem;
        listed.warning = self.warning;
    }
}

fn probe(root: &Path, path: &assets::AssetPath) -> Probed {
    let mut listed = Probed::default();
    match path.kind() {
        AssetKind::Image => match project_assets::probe_image(&path.join(root)) {
            Ok((width, height)) => {
                listed.width = Some(width);
                listed.height = Some(height);
            }
            Err(error) => listed.problem = Some(format!("{error:#}")),
        },
        AssetKind::Material => match assets::resolve(root, path)
            .map_err(|error| error.to_string())
            .and_then(|directory| {
                MaterialAsset::read(&directory).map_err(|error| error.to_string())
            }) {
            Ok(asset) => {
                listed.base = Some(asset.base.clone());
                listed.tuning = Some(asset.tuning);
                listed.maps = material_maps(&asset.maps);
                let unknown: Vec<String> = asset.unknown.iter().map(ToString::to_string).collect();
                listed.warning = (!unknown.is_empty()).then(|| unknown.join("\n"));
            }
            Err(error) => listed.problem = Some(error),
        },
        AssetKind::Audio => match asterune_audio::probe_file(path.join(root)) {
            Ok(metadata) => {
                listed.seconds = metadata.duration_seconds;
                listed.channels = Some(metadata.channels);
                listed.sample_rate = Some(metadata.sample_rate);
            }
            Err(error) => listed.problem = Some(error),
        },
        AssetKind::Font => {
            match assets::read_limited(&path.join(root), AssetKind::Font.max_bytes())
                .map_err(|error| error.to_string())
                .and_then(|bytes| text_metrics::custom_font_check(&bytes))
            {
                Ok(weight) => listed.width = Some(weight),
                Err(error) => listed.problem = Some(error),
            }
        }
        AssetKind::Video => match asterune_video::inspect(path.join(root)) {
            Ok(info) => {
                listed.width = (info.width > 0).then_some(info.width);
                listed.height = (info.height > 0).then_some(info.height);
                listed.seconds = Some(info.duration);
                listed.channels = info.audio_codec.as_ref().map(|_| 2);
            }
            Err(error) => listed.problem = Some(error.to_string()),
        },
        AssetKind::BakedLighting => {
            let mut header = [0_u8; 28];
            let read = asterune_platform::fs::File::open(path.join(root))
                .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut header));
            match read.map_err(|error| error.to_string()).and_then(|()| {
                asterune_game_core::baked_lighting::peek(&header).map_err(|error| error.to_string())
            }) {
                Ok(_) => {}
                Err(error) => listed.problem = Some(error),
            }
        }
        AssetKind::Bake => {
            match assets::read_limited(&path.join(root), AssetKind::Bake.max_bytes())
                .map_err(|error| error.to_string())
                .and_then(|bytes| asterune_bake::Bake::parse(&bytes))
            {
                Ok(bake) => {
                    listed.width = Some(bake.width);
                    listed.height = Some(bake.height);
                }
                Err(error) => listed.problem = Some(error),
            }
        }
        AssetKind::TextureGraph => {
            let read = assets::read_limited(&path.join(root), AssetKind::TextureGraph.max_bytes())
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    serde_json::from_slice::<serde_json::Value>(&bytes)
                        .map_err(|error| error.to_string())
                });
            match read {
                Ok(graph) => {
                    let size = |name: &str| {
                        graph
                            .get(name)
                            .and_then(serde_json::Value::as_u64)
                            .map(|size| size as u32)
                    };
                    listed.width = size("width");
                    listed.height = size("height");
                }
                Err(error) => listed.problem = Some(error),
            }
        }
        AssetKind::VolumeTexture => {
            let mut header = [0_u8; 104];
            let read = asterune_platform::fs::File::open(path.join(root))
                .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut header));
            match read.map_err(|error| error.to_string()).and_then(|()| {
                asterune_texture::volume::probe_ktx2_volume(&header)
                    .map_err(|error| error.to_string())
            }) {
                Ok([width, height, depth]) => {
                    listed.width = Some(width);
                    listed.height = Some(height);
                    listed.depth = Some(depth);
                }
                Err(error) => listed.problem = Some(error),
            }
        }
        kind @ (AssetKind::LightProfile | AssetKind::ColorGrade) => {
            let checked = assets::read_limited(&path.join(root), kind.max_bytes())
                .map_err(anyhow::Error::from)
                .and_then(|bytes| match kind {
                    AssetKind::LightProfile => {
                        project_assets::probe_light_profile(&bytes).map(|_| ())
                    }
                    _ => project_assets::probe_color_grade(&bytes)
                        .map(|size| listed.width = Some(size)),
                });
            if let Err(error) = checked {
                listed.problem = Some(format!("{error:#}"));
            }
        }
    }
    listed
}

pub(super) fn material_maps(maps: &assets::MaterialMaps) -> Vec<&'static str> {
    let mut held = vec!["color"];
    for (role, present) in [
        ("normal", maps.normal.is_some()),
        ("roughness", maps.roughness.is_some()),
        ("metalness", maps.metalness.is_some()),
        ("occlusion", maps.occlusion.is_some()),
        ("height", maps.height.is_some()),
    ] {
        if present {
            held.push(role);
        }
    }
    held
}

pub(super) fn names(value: &str, target: &str) -> bool {
    assets::names_entry(value, target)
}
