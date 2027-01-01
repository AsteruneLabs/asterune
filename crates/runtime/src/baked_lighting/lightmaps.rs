use std::sync::Arc;

use glam::{Quat, Vec3};

use super::{BakeInputs, InputsHasher, ProbeGridOrCube};
use crate::instance::object::{Geometry, GeometrySource};
use crate::instance::{InstanceId, LightmapsComponent};
use crate::world::World;

pub fn lightmap_scale(world: &World, id: InstanceId) -> Option<f32> {
    let object = world.object(id)?;
    let renderable = object.renderable.as_ref()?;
    let geometry = object.geometry.as_ref()?;
    let scale = renderable.lightmap_scale;
    (scale > 0.0
        && renderable.visible
        && renderable.transparency <= 0.001
        && object_source(geometry).is_some()
        && world.is_fixed(id))
    .then_some(scale)
}

pub fn object_source(geometry: &Geometry) -> Option<u64> {
    let mut hasher = InputsHasher::default();
    match &geometry.source {
        GeometrySource::Primitive(shape) => {
            hasher.bytes(&[1, *shape as u8]);
        }
        GeometrySource::Mesh(mesh) => {
            hasher.bytes(&[2]).u64(mesh.baked().key);
        }
        GeometrySource::Asset(asset) => {
            let id = asset.asset.trim();
            if id.is_empty() {
                return None;
            }
            hasher.bytes(&[3]).bytes(id.as_bytes());
            let content = model_content(id);
            if content != 0 {
                hasher.u64(content);
            }
            hasher
                .numbers(&asset.offset.to_array())
                .numbers(&asset.scale.to_array());
        }
    };
    hasher.numbers(&geometry.size.to_array());
    Some(hasher.finish())
}

const MODEL_RECHECK: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(1);

fn model_content(reference: &str) -> u64 {
    model_content_at(reference, asterune_platform::time::Instant::now())
}

pub(super) fn model_content_at(reference: &str, now: asterune_platform::time::Instant) -> u64 {
    struct Known {
        looked: asterune_platform::time::Instant,
        stamp: Option<(u64, asterune_platform::time::SystemTime)>,
        content: u64,
    }
    static KNOWN: std::sync::Mutex<Option<std::collections::HashMap<String, Known>>> =
        std::sync::Mutex::new(None);
    let reference = reference.trim();
    if reference.starts_with("astasset://")
        || reference.starts_with("http://")
        || reference.starts_with("https://")
    {
        return 0;
    }
    let file =
        std::path::Path::new(asterune_fs::path::from_file_url(reference).unwrap_or(reference));
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = known.get_or_insert_with(Default::default);
    if let Some(held) = known.get(reference)
        && now.saturating_duration_since(held.looked) < MODEL_RECHECK
    {
        return held.content;
    }
    let stamp = asterune_platform::fs::metadata(file)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    let content = match known.get(reference) {
        Some(held) if held.stamp == stamp && stamp.is_some() => held.content,
        _ => asterune_platform::fs::read(file).map_or(0, |bytes| {
            let hash = blake3::hash(&bytes);
            u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
        }),
    };
    known.insert(
        reference.to_owned(),
        Known {
            looked: now,
            stamp,
            content,
        },
    );
    content
}

pub fn lightmap_inputs(world: &World, settings: &LightmapsComponent, quality: f32) -> u64 {
    let whole = BakeInputs {
        kind: 3,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(1.0e7),
        settings: vec![
            settings.texels_per_metre,
            settings.max_atlas_size as f32,
            settings.padding as f32,
            settings.max_charts as f32,
            settings.bounces as f32,
            settings.samples as f32,
            quality,
        ],
    };
    let mut hasher = InputsHasher::default();
    hasher.u64(whole.hash(world));
    if let Some(sky) = world.sky() {
        for face in [
            &sky.skybox_hdr,
            &sky.skybox_rt,
            &sky.skybox_lf,
            &sky.skybox_up,
            &sky.skybox_dn,
            &sky.skybox_bk,
            &sky.skybox_ft,
        ] {
            hasher.bytes(face.trim().as_bytes()).bytes(&[0]);
        }
        hasher.numbers(&[sky.skybox_brightness, sky.skybox_rotation]);
    }
    let mut objects: Vec<(u64, u32, u64)> = world
        .objects()
        .filter_map(|(id, object)| {
            let scale = lightmap_scale(world, id)?;
            let model = match object.geometry.as_ref().map(|geometry| &geometry.source) {
                Some(GeometrySource::Asset(asset)) => model_content(asset.asset.trim()),
                _ => 0,
            };
            Some((
                world.instances().unique_id(id).unwrap_or(0),
                scale.to_bits(),
                model,
            ))
        })
        .collect();
    objects.sort_unstable();
    for (unique_id, scale, model) in objects {
        hasher.u64(unique_id).u64(u64::from(scale));
        if model != 0 {
            hasher.u64(model);
        }
    }
    hasher.finish()
}

impl World {
    pub fn lightmaps(&self) -> Option<&LightmapsComponent> {
        self.environment_components()?.lightmaps()
    }

    pub fn lightmap_bake(&self) -> Option<Arc<ProbeGridOrCube>> {
        let lightmaps = self.lightmaps().filter(|lightmaps| lightmaps.enabled)?;
        super::load(&lightmaps.baked_lighting).filter(|bake| bake.as_lightmaps().is_some())
    }
}
