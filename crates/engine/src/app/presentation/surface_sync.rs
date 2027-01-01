use std::collections::HashMap;
use std::rc::Rc;

use asterune_game_core::assets;
use asterune_game_core::instance::SurfaceAppearanceComponent;
use asterune_game_core::instance::object::{FarLook, Renderable};

use crate::app::CachedTexture;
use crate::app::asset_loader::{AssetKind, AssetLoader, Decoded, Fetch};
use crate::app::state::EngineState;
use crate::app::static_batch::PartRenderState;
use crate::render;
use crate::render::Gfx;
use crate::render::compressed::CompressedTexture;
use crate::render::mip_chain::MipContent;
use crate::render::{
    SURFACE_APPEARANCE, SURFACE_EMISSIVE, SURFACE_EMISSIVE_COLOR, SURFACE_EMISSIVE_MISSING,
    SURFACE_METALNESS, SURFACE_NORMAL, SURFACE_NORMAL_RG, SURFACE_OCCLUSION, SURFACE_ROUGHNESS,
    SurfaceAppearanceDescription, SurfaceBinding,
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct SurfaceMapsRequest {
    color: String,
    normal: String,
    metalness: String,
    roughness: String,
    emissive: String,
    occlusion: String,
    metallic_roughness: String,
    alpha_mode: u8,
    pub(crate) material_slot: u32,
    alpha_cutoff: u32,
    pub(crate) double_sided: bool,
    normal_scale: u32,
    occlusion_strength: u32,
}

#[derive(Default)]
pub(crate) struct SurfaceMapCache {
    seen: assets::AssetWatch,
    epoch: u64,
    entries: std::collections::HashMap<SurfaceMapsRequest, CachedSurfaceMaps>,
}

impl SurfaceMapsRequest {
    pub(crate) fn reached_by(&self, change: &assets::AssetChange) -> bool {
        self.sources().any(|source| change.reaches(source))
    }

    pub(super) fn sources(&self) -> impl Iterator<Item = &str> {
        [
            &self.color,
            &self.normal,
            &self.metalness,
            &self.roughness,
            &self.emissive,
            &self.occlusion,
            &self.metallic_roughness,
        ]
        .into_iter()
        .map(String::as_str)
        .filter(|source| !source.is_empty())
    }
}

struct CachedSurfaceMaps {
    maps: Rc<SurfaceBinding>,
    settled: bool,
    last_used: u64,
}

impl SurfaceMapCache {
    pub(crate) fn forget_changed(
        &mut self,
        textures: &mut HashMap<String, CachedTexture>,
    ) -> assets::AssetChange {
        let change = self.seen.poll();
        match &change {
            assets::AssetChange::Nothing => {}
            assets::AssetChange::Everything => {
                self.epoch += 1;
                self.entries.clear();
                textures.clear();
            }
            assets::AssetChange::Files(_) => {
                self.entries
                    .retain(|request, _| !request.reached_by(&change));
                textures.retain(|key, _| !change.mentioned_in(key));
            }
        }
        change
    }

    pub(super) fn evict(&mut self, loader: &AssetLoader) {
        self.entries.retain(|_, cached| {
            !loader.is_idle(cached.last_used) || Rc::strong_count(&cached.maps) > 1
        });
    }

    pub(crate) fn settled(&self, request: &SurfaceMapsRequest) -> bool {
        self.entries
            .get(request)
            .is_some_and(|cached| cached.settled)
    }
}

pub(crate) struct PartTextures<'a> {
    pub(crate) gfx: &'a Gfx,
    pub(crate) loader: &'a mut AssetLoader,
    pub(crate) textures: &'a mut HashMap<String, CachedTexture>,
    pub(crate) surface_maps: &'a mut SurfaceMapCache,
}

pub(crate) struct PartTextureStore {
    loader: AssetLoader,
    textures: HashMap<String, CachedTexture>,
    surface_maps: SurfaceMapCache,
}

impl PartTextureStore {
    pub(crate) fn new() -> Self {
        Self::loading_with(AssetLoader::new())
    }

    pub(crate) fn loading_with(loader: AssetLoader) -> Self {
        Self {
            loader,
            textures: HashMap::new(),
            surface_maps: SurfaceMapCache::default(),
        }
    }

    pub(crate) fn poll(&mut self) {
        self.loader.poll();
        self.surface_maps.forget_changed(&mut self.textures);
        let loader = &self.loader;
        self.surface_maps.evict(loader);
        self.textures.retain(|_, cached| {
            !loader.is_idle(cached.last_used) || Rc::strong_count(&cached.view) > 1
        });
    }

    #[cfg(test)]
    pub(crate) fn forget_decoded(&mut self) {
        self.loader.forget_place();
    }

    pub(crate) fn view<'a>(&'a mut self, gfx: &'a Gfx) -> PartTextures<'a> {
        PartTextures {
            gfx,
            loader: &mut self.loader,
            textures: &mut self.textures,
            surface_maps: &mut self.surface_maps,
        }
    }
}

pub(crate) fn part_surface_appearance(
    world: &asterune_game_core::World,
    part_id: u64,
) -> Option<SurfaceMapsRequest> {
    surface_request(world.object(part_id)?.renderable.as_ref()?, part_id)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FarPart {
    pub(crate) from_level: usize,
    pub(crate) surface: SurfaceMapsRequest,
}

pub(crate) fn part_far_look(world: &asterune_game_core::World, part_id: u64) -> Option<FarPart> {
    let object = world.object(part_id)?;
    let far = object.far_look()?;
    let look = far.worn_by(object.renderable.as_ref()?);
    Some(FarPart {
        from_level: usize::from(far.from_level.max(1)),
        surface: surface_request(&look, part_id)?,
    })
}

fn surface_request(look: &Renderable, part_id: u64) -> Option<SurfaceMapsRequest> {
    let surface = look.surface.as_deref()?;
    let material_slot = render::surface_appearance_slot(&SurfaceAppearanceDescription {
        part: part_id,
        color: surface.color,
        roughness: surface.roughness,
        metalness: surface.metalness,
        channels: surface.channels,
        variant: look
            .material_variant
            .as_deref()
            .map(|variant| (variant.to_owned(), look.material)),
    });
    Some(SurfaceMapsRequest {
        material_slot,
        ..surface_maps(surface)
    })
}

pub(super) fn worn_surfaces(look: &Renderable, far: Option<&FarLook>) -> Vec<SurfaceMapsRequest> {
    let far = far.map(|far| far.worn_by(look));
    std::iter::once(look)
        .chain(&far)
        .filter_map(|look| look.surface.as_deref())
        .map(surface_maps)
        .collect()
}

fn surface_maps(surface: &SurfaceAppearanceComponent) -> SurfaceMapsRequest {
    SurfaceMapsRequest {
        color: surface.color_map.trim().to_owned(),
        normal: surface.normal_map.trim().to_owned(),
        metalness: surface.metalness_map.trim().to_owned(),
        roughness: surface.roughness_map.trim().to_owned(),
        emissive: surface.emissive_mask.trim().to_owned(),
        occlusion: surface.occlusion_map.trim().to_owned(),
        metallic_roughness: surface.metallic_roughness_map.trim().to_owned(),
        alpha_mode: surface.alpha_mode,
        material_slot: 0,
        alpha_cutoff: surface.alpha_cutoff.to_bits(),
        double_sided: surface.double_sided,
        normal_scale: surface.normal_scale.to_bits(),
        occlusion_strength: surface.occlusion_strength.to_bits(),
    }
}

#[derive(Default)]
pub(crate) struct EntitySurfaces {
    seen: Option<(u64, u64)>,
    parts: Vec<EntitySurface>,
}

struct EntitySurface {
    handle: u32,
    part: u32,
    color: [f32; 3],
    request: SurfaceMapsRequest,
}

impl EntitySurfaces {
    pub(crate) fn collect(&mut self, entities: &asterune_game_core::entities::Entities) -> bool {
        let now = Some((entities.world().id(), entities.meshes().revision()));
        if self.seen == now {
            return false;
        }
        self.seen = now;
        self.parts.clear();
        for (handle, asset) in entities.meshes().iter() {
            for part in 0..asset.part_shapes().len() {
                let (Some(worn), Some(surface)) =
                    (asset.part_worn(part), render::entity_surface(asset, part))
                else {
                    continue;
                };
                let mut request = SurfaceMapsRequest {
                    material_slot: render::surface_appearance_slot(&surface),
                    ..surface_maps(&worn.surface)
                };
                if request.alpha_mode == 3 {
                    request.alpha_mode = 2;
                }
                self.parts.push(EntitySurface {
                    handle: handle - 1,
                    part: part as u32,
                    color: worn.color,
                    request,
                });
            }
        }
        true
    }

    pub(crate) fn resolve(
        &self,
        textures: &mut PartTextures<'_>,
    ) -> (Vec<render::EntityWorn>, bool) {
        let mut settled = true;
        let mut worn = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let maps = textures.resolve_surface_maps(&part.request);
            settled &= textures.surface_maps.settled(&part.request);
            if maps.color.is_some() || part.request.color.is_empty() {
                worn.push(render::EntityWorn {
                    handle: part.handle,
                    part: part.part,
                    maps,
                    material_slot: part.request.material_slot,
                    color: part.color,
                });
            }
        }
        (worn, settled)
    }
}

impl EngineState {
    pub(super) fn sync_surface_appearances(
        &mut self,
        snapshots: &[PartRenderState],
        indices: &[usize],
    ) {
        let change = self
            .parts_view
            .surface_maps
            .forget_changed(&mut self.parts_view.textures);
        if !matches!(change, assets::AssetChange::Nothing) {
            self.parts_view.preloads.let_go();
            self.parts_view.surfaces_worn.clear();
            self.parts_view.lods.impostors.retake();
            self.imported.settled.clear();
        }
        match &change {
            assets::AssetChange::Nothing => {}
            assets::AssetChange::Everything => self.imported.sources.clear(),
            assets::AssetChange::Files(_) => {
                for snapshot in snapshots {
                    if !snapshot.geometry_texture.is_empty()
                        && change.reaches(&snapshot.geometry_texture)
                    {
                        self.imported.sources.remove(&snapshot.id);
                    }
                }
            }
        }
        let epoch = self.parts_view.surface_maps.epoch;
        self.parts_view
            .surfaces_worn
            .resize(indices.len(), Default::default());
        for (at, snapshot) in indices.iter().map(|&index| &snapshots[index]).enumerate() {
            let stamp = (snapshot.revision, epoch);
            let worn = (snapshot.id, stamp.0, stamp.1);
            if self.parts_view.surfaces_worn[at] == worn {
                continue;
            }
            let request = snapshot.surface.as_ref().expect("filtered to surfaces");
            let reached = request.reached_by(&change);
            let mesh = self
                .parts_view
                .meshes
                .get(&snapshot.id)
                .or_else(|| self.custom_meshes.meshes.get(&snapshot.id))
                .or_else(|| self.imported.meshes.get(&snapshot.id));
            if !reached && mesh.is_some_and(|mesh| mesh.surface_sync_stamp == Some(stamp)) {
                self.parts_view.surfaces_worn[at] = worn;
                continue;
            }
            let resolved = self.part_textures().resolve_surface_maps(request);
            let settled = self.parts_view.surface_maps.entries[request].settled;
            let gfx = &self.gfx;
            let mesh = match self.parts_view.meshes.get_mut(&snapshot.id) {
                Some(mesh) => Some(mesh),
                None => self
                    .custom_meshes
                    .meshes
                    .get_mut(&snapshot.id)
                    .or_else(|| self.imported.meshes.get_mut(&snapshot.id)),
            };
            let Some(mesh) = mesh else {
                continue;
            };
            if mesh.surface_key() != Some(resolved.key) {
                mesh.set_surface_maps(
                    gfx,
                    resolved.color.as_deref(),
                    resolved.normal.as_deref(),
                    resolved.surface.as_deref(),
                    resolved.emissive.as_deref(),
                    resolved.flags,
                );
                mesh.set_surface_key(resolved.key);
            }
            mesh.set_surface_appearance_slot(request.material_slot);
            mesh.surface_residency = Some(resolved);
            mesh.surface_sync_stamp = settled.then_some(stamp);
            mesh.rewrite(gfx);
            if settled {
                self.parts_view.surfaces_worn[at] = worn;
            }
        }
    }

    pub(super) fn part_textures(&mut self) -> PartTextures<'_> {
        PartTextures {
            gfx: &self.gfx,
            loader: &mut self.asset_loader,
            textures: &mut self.parts_view.textures,
            surface_maps: &mut self.parts_view.surface_maps,
        }
    }
}

impl PartTextures<'_> {
    pub(crate) fn resolve_surface_maps(
        &mut self,
        request: &SurfaceMapsRequest,
    ) -> Rc<SurfaceBinding> {
        let frame = self.loader.frame();
        if let Some(cached) = self.surface_maps.entries.get_mut(request)
            && (cached.settled || (cached.last_used == frame && !self.loader.awaited()))
        {
            cached.last_used = frame;
            return Rc::clone(&cached.maps);
        }
        let (mut color, color_done) = self.mesh_texture(&request.color);
        if color.is_none() && !color_done {
            color = self.stand_in(&request.color);
        }
        let (normal, normal_done, normal_rg) =
            self.normal_texture(&request.normal, f32::from_bits(request.normal_scale));
        let (emissive, emissive_done) = self.mesh_texture(&request.emissive);
        let (surface, surface_done) =
            self.packed_surface_maps(request, emissive.is_some() || !emissive_done);
        let mut flags = SURFACE_APPEARANCE
            | (u32::from(request.alpha_mode.min(3)) << 6)
            | (((f32::from_bits(request.alpha_cutoff).clamp(0.0, 2.0) * 32767.0).round() as u32)
                << 8);
        if request.double_sided && request.alpha_mode == 2 && color.is_some() {
            flags |= render::SURFACE_FILTER_CUTOUT;
        }
        if normal.is_some() {
            flags |= SURFACE_NORMAL;
            if normal_rg {
                flags |= SURFACE_NORMAL_RG;
            }
        }
        if emissive.is_some() {
            flags |= SURFACE_EMISSIVE_COLOR;
        }
        if let Some((_, packed)) = &surface {
            flags |= packed;
        }
        if !request.emissive.is_empty() && flags & (SURFACE_EMISSIVE | SURFACE_EMISSIVE_COLOR) == 0
        {
            flags |= SURFACE_EMISSIVE_MISSING;
        }
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            request.hash(&mut hasher);
            self.surface_maps.epoch.hash(&mut hasher);
            color.hash(&mut hasher);
            normal.hash(&mut hasher);
            emissive.hash(&mut hasher);
            surface.as_ref().map(|(view, _)| view).hash(&mut hasher);
            flags.hash(&mut hasher);
            hasher.finish()
        };
        let settled = !request.sources().any(|source| self.loader.retrying(source))
            && color_done
            && normal_done
            && emissive_done
            && surface_done;
        let maps = Rc::new(SurfaceBinding {
            color,
            normal,
            emissive,
            surface: surface.map(|(view, _)| view),
            flags,
            key,
        });
        self.surface_maps.entries.insert(
            request.clone(),
            CachedSurfaceMaps {
                maps: Rc::clone(&maps),
                settled,
                last_used: frame,
            },
        );
        maps
    }

    fn stand_in(&mut self, source: &str) -> Option<Rc<wgpu::TextureView>> {
        let source = source.trim();
        if !asterune_platform::HAS_THREADS
            || !assets::AssetPath::parse(source)
                .is_ok_and(|path| path.kind() == assets::AssetKind::Image)
        {
            return None;
        }
        let key = format!("stand-in:{source}");
        if let Some(view) = self.cached_texture(&key) {
            return Some(view);
        }
        if self.loader.awaited() {
            return None;
        }
        let bytes = match self.loader.request(AssetKind::StandIn, source) {
            Fetch::Ready(decoded) => decoded.bytes(),
            Fetch::Pending | Fetch::Failed => return None,
        };
        if !self.loader.reserve_texture_upload(bytes) {
            return None;
        }
        let (device, queue) = (&self.gfx.device, &self.gfx.queue);
        let view = match self.loader.peek(AssetKind::StandIn, source)? {
            Decoded::Mips(levels) => render::upload_mip_chain(device, queue, levels, true, &key),
            Decoded::Compressed(texture) => texture.upload(device, queue, true, &key)?,
            _ => return None,
        };
        let view = Rc::new(view);
        self.textures.insert(
            key,
            CachedTexture {
                view: Rc::clone(&view),
                last_used: self.loader.frame(),
            },
        );
        Some(view)
    }

    fn normal_texture(
        &mut self,
        source: &str,
        scale: f32,
    ) -> (Option<Rc<wgpu::TextureView>>, bool, bool) {
        if source.is_empty() {
            return (None, true, false);
        }
        let key = format!("linear:{source}:{}", scale.to_bits());
        let two_channel = format!("rg:{source}");
        if (scale - 1.0).abs() <= f32::EPSILON
            && let Some(view) = self.cached_texture(&two_channel)
        {
            return (Some(view), true, true);
        }
        if let Some(view) = self.cached_texture(&key) {
            return (Some(view), true, false);
        }
        let unscaled = (scale - 1.0).abs() <= f32::EPSILON;
        let kind = if unscaled {
            AssetKind::WornTexture(MipContent::Normal)
        } else {
            AssetKind::MeshTexture
        };
        let image = match self.loader.request(kind, source) {
            Fetch::Ready(Decoded::Image(image)) => Picture::Image(std::sync::Arc::clone(image)),
            Fetch::Ready(Decoded::Compressed(texture)) if unscaled => {
                let texture = std::sync::Arc::clone(texture);
                let rg = texture.two_channel();
                let (view, done) =
                    self.compressed_texture(if rg { &two_channel } else { &key }, &texture, false);
                return (view, done, rg);
            }
            Fetch::Ready(Decoded::Compressed(texture)) => {
                Picture::Compressed(std::sync::Arc::clone(texture))
            }
            Fetch::Pending => return (None, false, false),
            Fetch::Ready(_) | Fetch::Failed => return (None, true, false),
        };
        let (view, done) = self.derived_texture(&key, &key, false, move || {
            Box::new(move || {
                let image =
                    image
                        .texels()
                        .ok_or_else(|| super::super::asset_loader::LoadError {
                            message: "this compressed normal map cannot be rescaled".to_owned(),
                            transient: false,
                            later: None,
                        })?;
                let image = if unscaled {
                    image
                } else {
                    std::sync::Arc::new(scale_normal_map(&image, scale))
                };
                Ok(Decoded::made(image, MipContent::Normal))
            })
        });
        (view, done, false)
    }

    fn packed_surface_maps(
        &mut self,
        request: &SurfaceMapsRequest,
        coloured_emission: bool,
    ) -> (Option<(Rc<wgpu::TextureView>, u32)>, bool) {
        let emissive_source = if coloured_emission {
            ""
        } else {
            request.emissive.as_str()
        };
        if request.metalness.is_empty()
            && request.roughness.is_empty()
            && emissive_source.is_empty()
            && request.occlusion.is_empty()
            && request.metallic_roughness.is_empty()
        {
            return (None, true);
        }
        let key = format!(
            "surface:{}|{}|{}|{}|{}|{}",
            request.metalness,
            request.roughness,
            emissive_source,
            request.occlusion,
            request.metallic_roughness,
            request.occlusion_strength
        );
        let every = [
            request.roughness.as_str(),
            &request.metalness,
            &request.metallic_roughness,
            &request.occlusion,
            emissive_source,
        ]
        .map(|source| !source.is_empty());
        if let Some(view) = self.cached_texture(&packed_key(&key, every)) {
            return (Some((view, packed_flags(every))), true);
        }
        let kind = if packed_already(request, emissive_source) {
            AssetKind::WornTexture(MipContent::Linear)
        } else {
            AssetKind::MeshTexture
        };
        let mut pending = false;
        let mut ready = |source: &str| {
            if source.is_empty() {
                return false;
            }
            match self.loader.request(kind, source) {
                Fetch::Ready(Decoded::Image(_) | Decoded::Compressed(_)) => true,
                Fetch::Pending => {
                    pending = true;
                    false
                }
                Fetch::Ready(_) | Fetch::Failed => false,
            }
        };
        let arrived = [
            ready(&request.roughness),
            ready(&request.metalness),
            ready(&request.metallic_roughness),
            ready(&request.occlusion),
            ready(emissive_source),
        ];
        if pending {
            return (None, false);
        }
        let flags = packed_flags(arrived);
        if flags == 0 {
            return (None, true);
        }
        let key = packed_key(&key, arrived);
        if let Some(view) = self.cached_texture(&key) {
            return (Some((view, flags)), true);
        }
        let direct = arrived[2]
            && !arrived[0]
            && !arrived[1]
            && !arrived[4]
            && (!arrived[3]
                || (request.occlusion == request.metallic_roughness
                    && f32::from_bits(request.occlusion_strength) == 1.0));
        if direct
            && let Some(Decoded::Compressed(texture)) =
                self.loader.peek(kind, &request.metallic_roughness)
        {
            let texture = std::sync::Arc::clone(texture);
            let (view, settled) = self.compressed_texture(&key, &texture, false);
            return (view.map(|view| (view, flags)), settled);
        }
        let loader = &self.loader;
        let fetch = |source: &str| -> Option<Picture> {
            match loader.peek(kind, source) {
                Some(Decoded::Image(image)) if !source.is_empty() => {
                    Some(Picture::Image(std::sync::Arc::clone(image)))
                }
                Some(Decoded::Compressed(texture)) if !source.is_empty() => {
                    Some(Picture::Compressed(std::sync::Arc::clone(texture)))
                }
                _ => None,
            }
        };
        let maps = PackedSources {
            metalness: fetch(&request.metalness),
            roughness: fetch(&request.roughness),
            emissive: fetch(emissive_source),
            occlusion: fetch(&request.occlusion),
            metallic_roughness: fetch(&request.metallic_roughness),
            occlusion_strength: f32::from_bits(request.occlusion_strength),
        };
        let (view, settled) = self.derived_texture(&key, &key, false, move || {
            Box::new(move || {
                Ok(Decoded::made(
                    std::sync::Arc::new(maps.decoded().pack()),
                    MipContent::Linear,
                ))
            })
        });
        (view.map(|view| (view, flags)), settled)
    }
}

fn packed_already(request: &SurfaceMapsRequest, emissive: &str) -> bool {
    !request.metallic_roughness.is_empty()
        && request.roughness.is_empty()
        && request.metalness.is_empty()
        && emissive.is_empty()
        && (request.occlusion.is_empty()
            || (request.occlusion == request.metallic_roughness
                && f32::from_bits(request.occlusion_strength) == 1.0))
}

fn packed_key(key: &str, arrived: [bool; 5]) -> String {
    let arrival = arrived
        .iter()
        .enumerate()
        .fold(0u8, |bits, (i, ready)| bits | (u8::from(*ready) << i));
    format!("{key}#{arrival}")
}

fn packed_flags(arrived: [bool; 5]) -> u32 {
    [
        SURFACE_ROUGHNESS,
        SURFACE_METALNESS,
        SURFACE_ROUGHNESS | SURFACE_METALNESS,
        SURFACE_OCCLUSION,
        SURFACE_EMISSIVE,
    ]
    .into_iter()
    .zip(arrived)
    .filter(|(_, arrived)| *arrived)
    .fold(0, |flags, (map, _)| flags | map)
}

enum Picture {
    Image(std::sync::Arc<image::RgbaImage>),
    Compressed(std::sync::Arc<CompressedTexture>),
}

impl Picture {
    fn texels(self) -> Option<std::sync::Arc<image::RgbaImage>> {
        match self {
            Self::Image(image) => Some(image),
            Self::Compressed(texture) => texture.decode().map(std::sync::Arc::new),
        }
    }
}

struct PackedSources {
    metalness: Option<Picture>,
    roughness: Option<Picture>,
    emissive: Option<Picture>,
    occlusion: Option<Picture>,
    metallic_roughness: Option<Picture>,
    occlusion_strength: f32,
}

impl PackedSources {
    fn decoded(self) -> PackedMaps {
        PackedMaps {
            metalness: self.metalness.and_then(Picture::texels),
            roughness: self.roughness.and_then(Picture::texels),
            emissive: self.emissive.and_then(Picture::texels),
            occlusion: self.occlusion.and_then(Picture::texels),
            metallic_roughness: self.metallic_roughness.and_then(Picture::texels),
            occlusion_strength: self.occlusion_strength,
        }
    }
}

struct PackedMaps {
    metalness: Option<std::sync::Arc<image::RgbaImage>>,
    roughness: Option<std::sync::Arc<image::RgbaImage>>,
    emissive: Option<std::sync::Arc<image::RgbaImage>>,
    occlusion: Option<std::sync::Arc<image::RgbaImage>>,
    metallic_roughness: Option<std::sync::Arc<image::RgbaImage>>,
    occlusion_strength: f32,
}

impl PackedMaps {
    fn pack(&self) -> image::RgbaImage {
        let (metalness, roughness, emissive, occlusion, metallic_roughness) = (
            self.metalness.as_deref(),
            self.roughness.as_deref(),
            self.emissive.as_deref(),
            self.occlusion.as_deref(),
            self.metallic_roughness.as_deref(),
        );
        let (width, height) = [
            metalness,
            roughness,
            emissive,
            occlusion,
            metallic_roughness,
        ]
        .into_iter()
        .flatten()
        .map(|image| image.dimensions())
        .max_by_key(|(width, height)| width * height)
        .unwrap_or((1, 1));
        fn fit(
            image: Option<&image::RgbaImage>,
            width: u32,
            height: u32,
        ) -> Option<std::borrow::Cow<'_, image::RgbaImage>> {
            image.map(|image| {
                if image.dimensions() == (width, height) {
                    std::borrow::Cow::Borrowed(image)
                } else {
                    std::borrow::Cow::Owned(image::imageops::resize(
                        image,
                        width,
                        height,
                        image::imageops::FilterType::Triangle,
                    ))
                }
            })
        }
        let (metalness, roughness, emissive, occlusion, metallic_roughness) = (
            fit(metalness, width, height),
            fit(roughness, width, height),
            fit(emissive, width, height),
            fit(occlusion, width, height),
            fit(metallic_roughness, width, height),
        );
        let mut packed = vec![0u8; width as usize * height as usize * 4];
        for (channel, map, fallback) in [
            (0, None, 255u8),
            (1, roughness.as_deref(), 128),
            (2, metalness.as_deref(), 0),
            (3, emissive.as_deref(), 255),
        ] {
            match map {
                Some(map) => {
                    for (texel, source) in texels_mut(&mut packed).zip(texels(map.as_raw())) {
                        texel[channel] = source[0];
                    }
                }
                None => {
                    for texel in texels_mut(&mut packed) {
                        texel[channel] = fallback;
                    }
                }
            }
        }
        if let Some(map) = metallic_roughness.as_deref() {
            for (texel, source) in texels_mut(&mut packed).zip(texels(map.as_raw())) {
                texel[1] = source[1];
                texel[2] = source[2];
            }
        }
        if let Some(map) = occlusion.as_deref() {
            let strength = self.occlusion_strength.clamp(0.0, 1.0);
            for (texel, source) in texels_mut(&mut packed).zip(texels(map.as_raw())) {
                texel[0] = (255.0 + strength * (f32::from(source[0]) - 255.0)).round() as u8;
            }
        }
        image::RgbaImage::from_raw(width, height, packed).expect("sized to fit")
    }
}

fn scale_normal_map(image: &image::RgbaImage, scale: f32) -> image::RgbaImage {
    let mut image = image.clone();
    for pixel in image.pixels_mut() {
        let n = glam::Vec3::new(
            (f32::from(pixel[0]) / 127.5 - 1.0) * scale,
            (f32::from(pixel[1]) / 127.5 - 1.0) * scale,
            f32::from(pixel[2]) / 127.5 - 1.0,
        )
        .normalize_or(glam::Vec3::Z);
        for channel in 0..3 {
            pixel[channel] = ((n[channel] * 0.5 + 0.5) * 255.0).round() as u8;
        }
    }
    image
}

fn texels(rgba: &[u8]) -> impl Iterator<Item = &[u8; 4]> {
    rgba.as_chunks::<4>().0.iter()
}

fn texels_mut(rgba: &mut [u8]) -> impl Iterator<Item = &mut [u8; 4]> {
    rgba.as_chunks_mut::<4>().0.iter_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_request() -> SurfaceMapsRequest {
        SurfaceMapsRequest {
            color: String::new(),
            normal: String::new(),
            metalness: String::new(),
            roughness: String::new(),
            emissive: String::new(),
            occlusion: String::new(),
            metallic_roughness: String::new(),
            alpha_mode: 0,
            material_slot: 0,
            alpha_cutoff: 0,
            double_sided: false,
            normal_scale: 1f32.to_bits(),
            occlusion_strength: 1f32.to_bits(),
        }
    }

    #[test]
    fn packed_maps_require_shared_source_image() {
        let packed = SurfaceMapsRequest {
            metallic_roughness: "orm.png".into(),
            occlusion: "orm.png".into(),
            ..plain_request()
        };
        assert!(packed_already(&packed, ""));
        assert!(!packed_already(&packed, "glow.png"));
        let with = |change: fn(&mut SurfaceMapsRequest)| {
            let mut request = packed.clone();
            change(&mut request);
            packed_already(&request, "")
        };
        assert!(with(|request| request.occlusion.clear()));
        assert!(!with(|request| request.occlusion = "ao.png".into()));
        assert!(!with(
            |request| request.occlusion_strength = 0.5f32.to_bits()
        ));
        assert!(!with(|request| request.roughness = "rough.png".into()));
        assert!(!with(|request| request.metalness = "metal.png".into()));
        assert!(!with(|request| request.metallic_roughness.clear()));
    }

    #[test]
    fn compressed_normals_are_scaled_first() {
        use render::compressed::{Effort, EncoderScope, test_encoder};
        static ENCODED: std::sync::Mutex<Vec<[u8; 3]>> = std::sync::Mutex::new(Vec::new());
        fn noting(width: u32, height: u32, rgba: &[u8], opaque: bool, effort: Effort) -> Vec<u8> {
            ENCODED.lock().unwrap().push([rgba[0], rgba[1], rgba[2]]);
            test_encoder(width, height, rgba, opaque, effort)
        }
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU");
        let _encoder = EncoderScope::new(noting);
        let source = asterune_testkit::scratch_path("leaning").with_extension("png");
        image::RgbaImage::from_pixel(256, 256, image::Rgba([218, 128, 218, 255]))
            .save(&source)
            .unwrap();
        let mut store = PartTextureStore::new();
        let mut format = |scale| {
            let until = asterune_platform::time::Instant::now()
                + asterune_platform::time::Duration::from_secs(20);
            loop {
                store.poll();
                let (view, done, _) = store
                    .view(&gfx)
                    .normal_texture(source.to_str().unwrap(), scale);
                if done {
                    break view.expect("normal texture").texture().format();
                }
                assert!(asterune_platform::time::Instant::now() < until);
                asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
            }
        };
        assert_eq!(format(1.0), wgpu::TextureFormat::Bc7RgbaUnorm);
        ENCODED.lock().unwrap().clear();
        assert_eq!(format(0.0), wgpu::TextureFormat::Bc7RgbaUnorm);
        let encoded = ENCODED.lock().unwrap().clone();
        assert!(!encoded.is_empty());
        for [x, y, z] in encoded {
            assert!(
                x.abs_diff(128) <= 2 && y.abs_diff(128) <= 2 && z >= 252,
                "leans: {x} {y} {z}"
            );
        }
        asterune_platform::fs::remove_file(source).unwrap();
    }

    #[test]
    fn emission_waits_for_mask() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU");
        let mask = asterune_testkit::scratch_path("emission_mask").with_extension("png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]))
            .save(&mask)
            .unwrap();
        let request = |emissive: &str| SurfaceMapsRequest {
            emissive: emissive.to_owned(),
            ..plain_request()
        };
        let mut store = PartTextureStore::new();
        let glowing = request(mask.to_str().unwrap());
        let first = store.view(&gfx).resolve_surface_maps(&glowing).flags;
        assert_ne!(first & SURFACE_EMISSIVE_MISSING, 0, "loading: {first:#x}");
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(10);
        let flags = loop {
            store.poll();
            let flags = store.view(&gfx).resolve_surface_maps(&glowing).flags;
            if flags & (SURFACE_EMISSIVE | SURFACE_EMISSIVE_COLOR) != 0 {
                break flags;
            }
            assert!(
                asterune_platform::time::Instant::now() < deadline,
                "the mask did not arrive"
            );
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        };
        assert_eq!(flags & SURFACE_EMISSIVE_MISSING, 0, "arrived: {flags:#x}");
        let plain = store.view(&gfx).resolve_surface_maps(&request("")).flags;
        assert_eq!(
            plain & SURFACE_EMISSIVE_MISSING,
            0,
            "no mask named: {plain:#x}"
        );
        asterune_platform::fs::remove_file(mask).unwrap();
    }

    #[test]
    fn pending_color_maps_use_placeholders() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU");
        let root = asterune_testkit::scratch("stand-in-project");
        let images = root.join("Images");
        asterune_platform::fs::create_dir_all(&images).unwrap();
        let requests: Vec<SurfaceMapsRequest> = (0..12u8)
            .map(|index| {
                image::RgbaImage::from_pixel(1024, 1024, image::Rgba([200, index, 0, 255]))
                    .save(images.join(format!("{index}.png")))
                    .unwrap();
                SurfaceMapsRequest {
                    color: format!("asset://Images/{index}.png"),
                    ..plain_request()
                }
            })
            .collect();
        assets::set_project_root(Some(root.clone()));
        let mut store = PartTextureStore::new();
        let mut seen = vec![Vec::new(); requests.len()];
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(30);
        let mut settled = 0;
        while settled < requests.len() {
            assert!(asterune_platform::time::Instant::now() < deadline);
            store.poll();
            settled = 0;
            for (request, seen) in requests.iter().zip(&mut seen) {
                let mut textures = store.view(&gfx);
                let maps = textures.resolve_surface_maps(request);
                let done = textures.surface_maps.settled(request);
                let look = (maps.color.as_ref().map(|view| view.texture().width()), done);
                if seen.last() != Some(&look) {
                    seen.push(look);
                }
                settled += usize::from(done);
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        assets::set_project_root(None);
        assert_eq!(
            seen.last().unwrap()[..],
            [(None, false), (Some(64), false), (Some(1024), true)]
        );
        for seen in &seen {
            assert_eq!(seen.last(), Some(&(Some(1024), true)));
        }
        assert_eq!(store.loader.stream().completed, 12 * 2);
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn compressed_normal_cache_preserves_material_scale() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU");
        if !gfx
            .device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        {
            return;
        }
        let source = asterune_testkit::scratch_path("normal.dds");
        let mut dds = vec![0u8; 128];
        dds[..4].copy_from_slice(b"DDS ");
        for (offset, value) in [(4, 124u32), (12, 4), (16, 4), (28, 3), (76, 32), (80, 4)] {
            dds[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        dds[84..88].copy_from_slice(b"ATI2");
        let channel = |value| [value, value, 0, 0, 0, 0, 0, 0];
        for _ in 0..3 {
            dds.extend(channel(180));
            dds.extend(channel(128));
        }
        asterune_platform::fs::write(&source, dds).unwrap();
        let mut store = PartTextureStore::new();
        let mut load = |scale| {
            let deadline = asterune_platform::time::Instant::now()
                + asterune_platform::time::Duration::from_secs(10);
            loop {
                store.poll();
                let (view, done, rg) = store
                    .view(&gfx)
                    .normal_texture(source.to_str().unwrap(), scale);
                if done {
                    break (view.expect("normal texture"), rg);
                }
                assert!(
                    asterune_platform::time::Instant::now() < deadline,
                    "normal map did not settle"
                );
                asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
            }
        };
        let (unscaled, rg) = load(1.0);
        assert!(rg);
        let (flat, rg) = load(0.0);
        assert!(!rg, "rescaled texels rebuild blue on the loader thread");
        assert!(!Rc::ptr_eq(&unscaled, &flat));
        let (again, rg) = load(1.0);
        assert!(rg && Rc::ptr_eq(&again, &unscaled));
        asterune_platform::fs::remove_file(source).unwrap();
    }
}
