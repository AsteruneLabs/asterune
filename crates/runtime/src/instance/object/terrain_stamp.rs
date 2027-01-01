use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

use asterune_core_types::terrain::features::{Feature, FeatureKind, Landform, Stamp, StampMode};
use asterune_core_types::terrain::heightmap::Heightmap;
use asterune_core_types::terrain::picture::Picture;
use asterune_core_types::terrain::tiles::KEEP_MATERIAL;
use asterune_core_types::terrain::{TerrainField, TerrainMaterial, algorithms};
use rustc_hash::FxHashMap;

use super::TerrainStamp;
use super::curve_terrain::{layer_or, warn_of_missing};
use crate::assets::{AssetError, AssetKind, AssetWatch, made_count, read_content};
use crate::instance::{InstanceArena, InstanceId};

const MOST_SIDE: u32 = 2048;
const KEPT: usize = 24;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Source {
    Land(Landform, u32),
    Image(String),
}

#[derive(Clone)]
struct Shown {
    number: u64,
    picture: Picture,
}

impl Shown {
    fn of(map: Heightmap) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (map.width, map.depth).hash(&mut hasher);
        hasher.write(bytemuck::cast_slice(&map.heights));
        Self {
            number: hasher.finish(),
            picture: Picture::new(map.width, map.depth, map.heights),
        }
    }
}

struct Pictures {
    watch: AssetWatch,
    known: FxHashMap<Source, (Shown, u64)>,
    later: Vec<(Source, u64)>,
    clock: u64,
}

fn pictures() -> MutexGuard<'static, Option<Pictures>> {
    static PICTURES: Mutex<Option<Pictures>> = Mutex::new(None);
    PICTURES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn look_again() {
    if let Some(pictures) = pictures().as_mut() {
        let change = pictures.watch.poll();
        pictures.known.retain(|source, _| match source {
            Source::Land(..) => true,
            Source::Image(image) => !change.reaches(image),
        });
        let made = made_count();
        let due = pictures.later.extract_if(.., |(_, seen)| *seen != made);
        for (source, _) in due {
            pictures.known.remove(&source);
        }
    }
}

fn source(stamp: &TerrainStamp) -> Source {
    let form = match stamp.shape {
        0 => Landform::Hill,
        1 => Landform::Mountain,
        2 => Landform::Ridge,
        3 => Landform::Mesa,
        4 => Landform::Crater,
        _ => return Source::Image(stamp.image.trim().to_owned()),
    };
    Source::Land(form, stamp.seed)
}

fn picture(source: Source) -> Shown {
    let known = pictures().as_mut().and_then(|held| held.find(&source));
    if let Some(known) = known {
        return known;
    }
    let made = made_count();
    let read = read(&source);
    let later = matches!(read, Err(Unread::Later));
    let map = read.unwrap_or_else(|error| {
        if let Unread::Failed(error) = error {
            tracing::warn!("A TerrainStamp's image cannot be read: {error}");
        }
        Heightmap {
            width: 0,
            depth: 0,
            heights: Vec::new(),
        }
    });
    let picture = Shown::of(map);
    let mut pictures = pictures();
    let pictures = pictures.get_or_insert_with(|| Pictures {
        watch: AssetWatch::new(),
        known: FxHashMap::default(),
        later: Vec::new(),
        clock: 0,
    });
    if later {
        pictures.later.push((source.clone(), made));
    }
    pictures.keep(source, picture)
}

enum Unread {
    Later,
    Failed(String),
}

impl From<String> for Unread {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl Pictures {
    fn find(&mut self, source: &Source) -> Option<Shown> {
        let (picture, used) = self.known.get_mut(source)?;
        self.clock += 1;
        *used = self.clock;
        Some(picture.clone())
    }

    fn keep(&mut self, source: Source, picture: Shown) -> Shown {
        self.clock += 1;
        let (picture, _) = self.known.entry(source).or_insert((picture, self.clock));
        let picture = picture.clone();
        self.forget_idle();
        picture
    }

    fn forget_idle(&mut self) {
        let idle = |shown: &Shown| !shown.picture.is_shared();
        let held = self.known.values();
        let mut idle_since: Vec<u64> = held
            .filter(|(picture, _)| idle(picture))
            .map(|(_, used)| *used)
            .collect();
        let over = idle_since.len().saturating_sub(KEPT);
        if over == 0 {
            return;
        }
        idle_since.sort_unstable();
        let last = idle_since[over - 1];
        self.known
            .retain(|_, (picture, used)| !idle(picture) || *used > last);
    }
}

fn read(source: &Source) -> Result<Heightmap, Unread> {
    let algorithms = algorithms().ok_or_else(|| "this build has no terrain module".to_owned())?;
    match source {
        Source::Land(form, seed) => Ok((algorithms.landform)(*form, *seed)),
        Source::Image(image) if image.is_empty() => Ok(Heightmap {
            width: 0,
            depth: 0,
            heights: Vec::new(),
        }),
        Source::Image(image) => {
            let bytes = read_content(image, AssetKind::Image).map_err(|error| match error {
                AssetError::StillMaking => Unread::Later,
                error => Unread::Failed(format!("{image}: {error}")),
            })?;
            let map = (algorithms.decode_heightmap)(&bytes)
                .map_err(|error| format!("{image}: {error}"))?;
            Ok(thinned(map))
        }
    }
}

fn thinned(map: Heightmap) -> Heightmap {
    let by = map.width.max(map.depth).div_ceil(MOST_SIDE);
    if by <= 1 {
        return map;
    }
    let (width, depth) = (map.width / by, map.depth / by);
    let heights = (0..depth)
        .flat_map(|z| (0..width).map(move |x| (x, z)))
        .map(|(x, z)| {
            let block = (0..by).flat_map(|dz| (0..by).map(move |dx| (x * by + dx, z * by + dz)));
            let sum: f32 = block
                .map(|(x, z)| map.heights[(z * map.width + x) as usize])
                .sum();
            sum / (by * by) as f32
        })
        .collect();
    Heightmap {
        width,
        depth,
        heights,
    }
}

fn settings(arena: &InstanceArena, id: InstanceId) -> Option<&TerrainStamp> {
    arena
        .object(id)?
        .terrain_stamp()
        .filter(|stamp| stamp.enabled)
}

pub(super) fn key(arena: &InstanceArena, field: &TerrainField, id: InstanceId) -> Option<u64> {
    let settings = settings(arena, id)?;
    let pose = arena.world_pose(id)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    picture(source(settings)).number.hash(&mut hasher);
    for value in pose
        .position
        .to_array()
        .into_iter()
        .chain(pose.rotation.to_array())
        .chain(settings.size.to_array())
        .chain([settings.falloff, settings.bare_slope])
    {
        value.to_bits().hash(&mut hasher);
    }
    (settings.mode, made_of(settings, field), settings.order).hash(&mut hasher);
    Some(hasher.finish())
}

fn made_of(settings: &TerrainStamp, field: &TerrainField) -> TerrainMaterial {
    layer_or(
        field.palette(),
        &settings.layer,
        settings.material,
        TerrainMaterial::ROCK,
    )
}

pub(super) fn feature(
    arena: &InstanceArena,
    field: &TerrainField,
    id: InstanceId,
    stamp: u64,
) -> Option<Feature> {
    let settings = settings(arena, id)?;
    let pose = arena.world_pose(id)?;
    let picture = picture(source(settings));
    let material = if settings.bare_slope >= 90.0 {
        KEEP_MATERIAL
    } else {
        warn_of_missing(field.palette(), &settings.layer);
        made_of(settings, field).index()
    };
    Some(Feature {
        stamp,
        order: settings.order,
        material,
        ..Feature::new(
            id,
            FeatureKind::Stamp(Stamp {
                mode: match settings.mode {
                    0 => StampMode::Add,
                    1 => StampMode::Raise,
                    2 => StampMode::Lower,
                    _ => StampMode::Replace,
                },
                position: pose.position,
                rotation: pose.rotation,
                size: settings.size,
                picture: picture.picture,
                falloff: settings.falloff,
                bare_from: settings.bare_slope,
            }),
        )
    })
}
