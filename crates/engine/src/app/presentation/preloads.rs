use std::collections::HashMap;
use std::rc::Rc;

use asterune_game_core::World;
use asterune_game_core::instance::GeometryComponent;
use asterune_game_core::instance::object::ObjectComponent;
use asterune_game_core::world::content::PictureRequest;

use super::geometry_sync::{drawn_triangles, geometry_key};
use super::surface_sync::{PartTextures, SurfaceMapsRequest, worn_surfaces};
use crate::app::gpu_slot::GpuSlot;
use crate::app::lod_workers::LodWorkers;
use crate::app::state::EngineState;
use crate::app::state::IdMap;
use crate::render::{self, Gfx, LodIndices, MeshLods, SurfaceBinding};

const LET_GO_EVERY: u64 = 60;

#[derive(Default)]
pub(in crate::app) struct Preloads {
    waiting: Vec<(PictureRequest, Vec<Look>)>,
    held: IdMap<Worn>,
    meshes: MeshPreloads,
}

struct Look {
    object: u64,
    surfaces: Vec<SurfaceMapsRequest>,
    texture: String,
    mesh: Option<MeshLook>,
}

struct Worn {
    #[expect(dead_code, reason = "held, so that the pictures stay")]
    pictures: (Vec<Rc<SurfaceBinding>>, Option<Rc<wgpu::TextureView>>),
    mesh: Option<MeshId>,
}

#[derive(Clone)]
struct MeshLook {
    mesh: GeometryComponent,
    double_sided: bool,
    textured: bool,
}

type MeshId = (usize, bool, bool);

impl MeshLook {
    fn of(object: &ObjectComponent) -> Option<Self> {
        let look = object.renderable.as_ref()?;
        let mesh = object.geometry.as_ref()?.source.mesh()?;
        let skinned = mesh
            .deformation()
            .is_some_and(|deformation| !deformation.bones.is_empty());
        let surface = look.surface.as_deref();
        (!skinned).then(|| Self {
            mesh: mesh.clone(),
            double_sided: surface.is_some_and(|surface| surface.double_sided),
            textured: surface.is_some() || !look.texture().trim().is_empty(),
        })
    }

    fn id(&self) -> MeshId {
        (self.mesh.address(), self.double_sided, self.textured)
    }

    fn make(&self, gpu: &GpuSlot) -> Option<ReadyMesh> {
        let baked = self.mesh.baked();
        if baked.is_empty() {
            return None;
        }
        let (vertices, indices) = drawn_triangles(baked, self.double_sided);
        let levels = render::lod_indices(&vertices, &indices, self.textured, false);
        let gpu = gpu.read();
        Some(ReadyMesh {
            key: geometry_key(baked.key, self.double_sided, self.textured),
            levels,
            geometry: render::Geometry::in_pieces_on(&gpu.as_ref()?.device, &vertices, &indices),
        })
    }
}

struct ReadyMesh {
    key: u64,
    geometry: render::Geometry,
    levels: LodIndices,
}

#[derive(Default)]
struct MeshPreloads {
    workers: Option<Option<LodWorkers<Option<ReadyMesh>>>>,
    gpu: GpuSlot,
    asked: HashMap<MeshId, (MeshLook, Option<Option<u64>>)>,
    jobs: IdMap<MeshId>,
    sent: u64,
    made: IdMap<Rc<MeshLods>>,
}

impl MeshPreloads {
    fn ready(&mut self, gfx: &Gfx, look: &MeshLook) -> bool {
        let id = look.id();
        if let Some((_, key)) = self.asked.get(&id) {
            return key.is_some();
        }
        let workers = self
            .workers
            .get_or_insert_with(|| LodWorkers::start("mesh-preload"));
        let Some(workers) = workers else { return true };
        self.sent += 1;
        self.jobs.insert(self.sent, id);
        self.asked.insert(id, (look.clone(), None));
        self.gpu.hold(gfx);
        let (look, gpu) = (look.clone(), self.gpu.clone());
        workers.send(self.sent, move || look.make(&gpu));
        false
    }

    fn take_made(&mut self, gfx: &Gfx) {
        let Some(Some(workers)) = &self.workers else {
            return;
        };
        for (job, made) in workers.finished() {
            let asked = self
                .jobs
                .remove(&job)
                .and_then(|id| self.asked.get_mut(&id));
            let Some((_, key)) = asked else { continue };
            *key = Some(made.as_ref().map(|made| made.key));
            if let Some(made) = made {
                let lods = MeshLods::upload(gfx, Rc::new(made.geometry), &[], &made.levels);
                self.made.insert(made.key, lods);
            }
        }
    }

    fn keep(&mut self, worn: &std::collections::HashSet<MeshId>) {
        self.asked.retain(|id, _| worn.contains(id));
        let drawn = self.asked.values().filter_map(|(_, key)| (*key)?);
        let drawn: std::collections::HashSet<u64> = drawn.collect();
        self.made.retain(|key, _| drawn.contains(key));
    }
}

impl Drop for MeshPreloads {
    fn drop(&mut self) {
        self.gpu.release();
    }
}

impl Look {
    fn of(world: &World, object: u64) -> Option<Self> {
        let worn = world.object(object)?;
        let look = worn.renderable.as_ref()?;
        Some(Self {
            object,
            surfaces: worn_surfaces(look, worn.far_look()),
            texture: look.texture().trim().to_owned(),
            mesh: MeshLook::of(worn),
        })
    }

    fn load(&self, textures: &mut PartTextures<'_>, meshes: &mut MeshPreloads) -> (Worn, bool) {
        let (texture, mut done) = textures.mesh_texture(&self.texture);
        let mut surfaces = Vec::with_capacity(self.surfaces.len());
        for request in &self.surfaces {
            surfaces.push(textures.resolve_surface_maps(request));
            done &= textures.surface_maps.settled(request)
                || request.sources().any(|map| textures.loader.retrying(map));
        }
        if let Some(mesh) = &self.mesh {
            done &= meshes.ready(textures.gfx, mesh);
        }
        let worn = Worn {
            pictures: (surfaces, texture),
            mesh: self.mesh.as_ref().map(MeshLook::id),
        };
        (worn, done)
    }
}

impl Preloads {
    pub(in crate::app) fn begin(&mut self, world: &mut World) {
        for request in world.drain_picture_requests() {
            let objects = request.objects.iter();
            let looks = objects.filter_map(|id| Look::of(world, *id)).collect();
            self.waiting.push((request, looks));
        }
    }

    pub(super) fn let_go(&mut self) {
        self.held.clear();
    }

    pub(super) fn mesh(&self, key: u64) -> Option<Rc<MeshLods>> {
        self.meshes.made.get(&key).cloned()
    }

    fn step(&mut self, world: &mut World, textures: &mut PartTextures<'_>) {
        if textures.loader.frame().is_multiple_of(LET_GO_EVERY) {
            self.held.retain(|id, _| world.node(*id).is_some());
            let held = self.held.values().filter_map(|worn| worn.mesh);
            self.meshes.keep(&held.collect());
        }
        self.meshes.take_made(textures.gfx);
        textures.loader.set_awaited(true);
        self.waiting.retain(|(request, looks)| {
            let mut done = true;
            for look in looks {
                let (worn, arrived) = look.load(textures, &mut self.meshes);
                self.held.insert(look.object, worn);
                done &= arrived;
            }
            if done {
                let failed = request.pictures.iter().filter_map(|picture| {
                    let why = textures.loader.texture_failure(picture)?;
                    Some((picture.clone(), why.to_owned()))
                });
                world.complete_picture_request(request, failed.collect());
            }
            !done
        });
        textures.loader.set_awaited(false);
    }
}

impl EngineState {
    pub(super) fn step_preloads(&mut self) {
        let mut preloads = std::mem::take(&mut self.parts_view.preloads);
        let world = self.world.clone();
        preloads.step(&mut world.borrow_mut(), &mut self.part_textures());
        self.parts_view.preloads = preloads;
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::assets;
    use asterune_game_core::instance::object::{ObjectComponent, Renderable};
    use asterune_game_core::instance::{
        ClassId, InstanceComponent, InstanceId, SurfaceAppearanceComponent,
    };
    use asterune_game_core::world::content::AssetStatus;
    use asterune_game_core::world_api::{ContentItem, WorldEdit};

    use super::*;
    use crate::app::asset_loader::{AssetKind, AssetLoader};
    use crate::app::presentation::geometry_sync::surface_geometry_key;
    use crate::app::presentation::surface_sync::PartTextureStore;
    use crate::render::Gfx;

    fn model(world: &mut World, color: &str, roughness: &str) -> (InstanceId, InstanceId) {
        let look = Renderable {
            surface: Some(Box::new(SurfaceAppearanceComponent {
                color_map: color.to_owned(),
                roughness_map: roughness.to_owned(),
                ..Default::default()
            })),
            ..Default::default()
        };
        let object = ObjectComponent {
            renderable: Some(look),
            ..Default::default()
        };
        let instances = world.instances_mut();
        let folder = instances.allocate(ClassId::Folder, "Model", InstanceComponent::None);
        let object = InstanceComponent::Object(object);
        let object = instances.allocate(ClassId::Object, "Piece", object);
        instances.set_parent(object, Some(folder)).unwrap();
        (folder, object)
    }

    #[test]
    fn draw_reuses_preloaded_mesh() {
        use asterune_game_core::instance::object::GeometrySource;
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let mut sheet = asterune_game_core::instance::geometry::EditableMesh::new();
        let corners: Vec<_> = (0..17 * 17)
            .map(|at| sheet.add_vertex(glam::Vec3::new((at % 17) as f32, 0.0, (at / 17) as f32)))
            .collect();
        for at in (0..16 * 16).map(|cell| cell / 16 * 17 + cell % 16) {
            sheet.add_face(&[at, at + 17, at + 18, at + 1].map(|corner| corners[corner]));
        }
        let sheet = GeometryComponent::from_mesh(sheet);
        let mut world = World::new();
        for double_sided in [false, true] {
            let look = Renderable {
                surface: double_sided.then(|| {
                    Box::new(SurfaceAppearanceComponent {
                        double_sided,
                        ..Default::default()
                    })
                }),
                ..Default::default()
            };
            let object = world.spawn(asterune_game_core::world_api::Object::block());
            let held = world.instances_mut().object_mut(object).unwrap();
            held.geometry.as_mut().unwrap().source = GeometrySource::Mesh(Box::new(sheet.clone()));
            held.renderable = Some(look);
            let mut preloads = Preloads::default();
            let mut store = PartTextureStore::new();
            let waits = WorldEdit::new(&mut world)
                .assets_mut()
                .preload(vec![ContentItem::Instance(object)])
                .unwrap();
            let batch = waits.until.expect("the mesh is not made yet").id;
            let ended = |world: &World| {
                let ends = world.content_events();
                ends.since(0).any(|end| end.batch == batch)
            };
            preloads.begin(&mut world);
            preloads.step(&mut world, &mut store.view(&gfx));
            for _ in 0..2000 {
                if ended(&world) {
                    break;
                }
                asterune_platform::thread::sleep(std::time::Duration::from_millis(5));
                preloads.step(&mut world, &mut store.view(&gfx));
            }
            assert!(ended(&world), "the batch never ended");

            let mut drawn = crate::app::static_batch::PartRenderCache::default();
            drawn.refresh(&mut world);
            let part = drawn.snapshots.iter().find(|part| part.id == object);
            let part = part.expect("the sheet is drawn");
            let key = surface_geometry_key(part.geometry.as_ref().unwrap().key, part);
            let lods = preloads.mesh(key).expect("found by the key it is drawn by");
            assert_eq!(lods.level_count() > 1, !double_sided, "with its levels");

            world.instances_mut().destroy(object).unwrap();
            for _ in 0..2 * LET_GO_EVERY {
                store.poll();
                preloads.step(&mut world, &mut store.view(&gfx));
            }
            assert!(preloads.mesh(key).is_none(), "kept after its Object went");
        }
    }

    #[test]
    fn preload_alternates_with_visible_scene() {
        const COLOR: &str = "asset://images/Paint.png";
        const ROUGHNESS: &str = "asset://images/Rough.png";
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let mut world = World::new();
        let (folder, painted) = model(&mut world, COLOR, ROUGHNESS);
        let mut store = PartTextureStore::loading_with(AssetLoader::with_threads(0));
        for index in 0..20 {
            let scenery = format!("asset://images/Scenery{index}.png");
            store.view(&gfx).mesh_texture(&scenery);
        }
        for request in &Look::of(&world, painted).unwrap().surfaces {
            store.view(&gfx).resolve_surface_maps(request);
        }
        let mut preloads = Preloads::default();
        let waits = WorldEdit::new(&mut world)
            .assets_mut()
            .preload(vec![ContentItem::Instance(folder)])
            .unwrap();
        assert!(waits.until.is_some());
        preloads.begin(&mut world);
        preloads.step(&mut world, &mut store.view(&gfx));

        let mut view = store.view(&gfx);
        let loader = &mut view.loader;
        let queued = std::iter::from_fn(|| loader.next_queued());
        let loads = queued
            .filter(|(kind, _)| matches!(kind, AssetKind::MeshTexture | AssetKind::WornTexture(_)));
        let order: Vec<_> = loads.map(|(_, source)| source).collect();
        assert_eq!(order.len(), 22, "each is loaded once: {order:?}");
        for picture in [COLOR, ROUGHNESS] {
            let turn = order.iter().position(|source| source == picture).unwrap();
            assert!(turn < 4, "{picture} is number {turn}");
        }
    }

    #[test]
    fn preloaded_model_displays_textures_immediately() {
        const COLOR: &str = "asset://images/Paint.png";
        const ROUGHNESS: &str = "asset://images/Rough.png";
        const MISSING: &str = "asset://images/Missing.png";
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let root = asterune_testkit::scratch_path("picture-preloads");
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        for name in ["Paint", "Rough"] {
            let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([90, 120, 30, 255]));
            picture
                .save(root.join(format!("images/{name}.png")))
                .unwrap();
        }
        assets::set_project_root(Some(root.clone()));

        let mut world = World::new();
        let (whole, painted) = model(&mut world, COLOR, ROUGHNESS);
        let (broken, _) = model(&mut world, COLOR, MISSING);
        let mut preloads = Preloads::default();
        let mut store = PartTextureStore::new();
        let waits = WorldEdit::new(&mut world)
            .assets_mut()
            .preload(vec![
                ContentItem::Instance(whole),
                ContentItem::Instance(broken),
            ])
            .unwrap();
        assert_eq!(waits.value, [COLOR, ROUGHNESS, MISSING]);
        let batch = waits.until.expect("nothing is loaded yet").id;
        let ended = |world: &World| {
            world
                .content_events()
                .since(0)
                .any(|end| end.batch == batch)
        };
        preloads.begin(&mut world);
        assert_eq!(world.asset_status(COLOR), AssetStatus::Loading);
        for _ in 0..1000 {
            store.poll();
            preloads.step(&mut world, &mut store.view(&gfx));
            if ended(&world) {
                break;
            }
            asterune_platform::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(ended(&world), "the batch never ended");
        assert_eq!(world.asset_status(COLOR), AssetStatus::Loaded);
        assert_eq!(world.asset_status(MISSING), AssetStatus::Failed);

        asterune_platform::fs::remove_dir_all(&root).unwrap();
        for _ in 0..1000 {
            store.poll();
            preloads.step(&mut world, &mut store.view(&gfx));
        }
        store.forget_decoded();
        let mut request = Look::of(&world, painted).unwrap().surfaces.remove(0);
        request.material_slot = 7;
        let mut textures = store.view(&gfx);
        let worn = textures.resolve_surface_maps(&request);
        assert!(worn.color.is_some() && worn.surface.is_some());
        assert!(textures.surface_maps.settled(&request));

        world.instances_mut().destroy(whole).unwrap();
        for _ in 0..1000 {
            store.poll();
            preloads.step(&mut world, &mut store.view(&gfx));
        }
        let gone = |id| !preloads.held.contains_key(&id);
        assert!(gone(painted), "kept after its Object went");

        assets::set_project_root(None);
    }
}
