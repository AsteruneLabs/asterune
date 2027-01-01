use std::sync::Arc;

use asterune_engine::lightmaps::object_mesh;
use asterune_game_core::World;
use asterune_game_core::baked_lighting::{
    self, BakeQuality, LightmapBake, LightmapVertex, LightmappedObject, ProbeGridOrCube,
};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{ComponentClass, InstanceId, LightmapsComponent};
use asterune_geometry::lightmap::{self, Lamp, LampShape, Light, Object, Scene, Settings};
use asterune_luau_contract::AstraType;
use asterune_render::render::effects::LightKind;
use asterune_render::render::{self as renderer, SceneLight};
use glam::{Vec2, Vec3};
use serde::Serialize;

use super::StudioHost;
use crate::i18n::tr;
use crate::tasks::{Commit, TaskContext, TaskError, TaskId};

const PAGE_PREFIX: &str = "lightmaps/";

pub(crate) struct LightmapJob {
    pub(crate) scene: Scene,
    pub(crate) settings: Settings,
    pub(crate) keys: Vec<(u64, u64)>,
    pub(crate) environment: InstanceId,
    pub(crate) inputs: u64,
    pub(crate) quality: BakeQuality,
    pictures: Vec<LampPictures>,
    sky: Option<asterune_engine::lightmaps::SkySource>,
}

pub(crate) fn lightmap_job(world: &World, quality: BakeQuality) -> Result<LightmapJob, String> {
    let environment = world
        .environment_id()
        .ok_or_else(|| tr!("lighting.errors.no_lightmaps"))?;
    let component = world
        .lightmaps()
        .ok_or_else(|| tr!("lighting.errors.no_lightmaps"))?
        .clone();
    let mut objects = Vec::new();
    let mut keys = Vec::new();
    let mut lightmapped = 0;
    for drawable in world.drawables() {
        let renderable = drawable.renderable;
        if !renderable.visible || renderable.transparency > 0.001 || !world.is_fixed(drawable.id) {
            continue;
        }
        let Some(mesh) = object_mesh(world, drawable.id) else {
            continue;
        };
        let unique_id = world.instances().unique_id(drawable.id);
        let scale = unique_id
            .and_then(|_| baked_lighting::lightmap_scale(world, drawable.id))
            .unwrap_or(0.0);
        lightmapped += usize::from(scale > 0.0);
        let albedo = Vec3::from_slice(&renderable.color[..3]).clamp(Vec3::ZERO, Vec3::ONE);
        objects.push(Object {
            vertices: mesh
                .vertices
                .iter()
                .map(|vertex| lightmap::Vertex {
                    position: Vec3::from_array(vertex.position),
                    normal: Vec3::from_array(vertex.normal),
                    uv: Vec2::from_array(vertex.uv),
                    uv2: Vec2::from_array(vertex.uv2),
                    color: vertex.color.map(|channel| f32::from(channel) / 65535.0),
                })
                .collect(),
            indices: mesh.indices,
            transform: mesh.model,
            own_uvs: !mesh.primitive && has_own_uvs(&mesh.vertices),
            albedo,
            emissive: if renderable.material == asterune_game_core::enums::MATERIAL_GLOW {
                albedo
            } else {
                Vec3::ZERO
            },
            scale,
        });
        keys.push((unique_id.unwrap_or(0), mesh.source));
    }
    if lightmapped == 0 {
        return Err(tr!("lighting.errors.nothing_lightmapped"));
    }
    let settings = settings_of(&component, quality);
    let (lights, pictures) = lights(world);
    Ok(LightmapJob {
        scene: Scene {
            objects,
            lights,
            sky: SceneLight::of(&world.lighting).ambient,
            sky_map: None,
            indoor: SceneLight::of(&world.lighting).indoor_ambient,
        },
        settings,
        keys,
        environment,
        inputs: baked_lighting::lightmap_inputs(world, &component, quality_number(quality)),
        quality,
        pictures,
        sky: asterune_engine::lightmaps::SkySource::of(world),
    })
}

fn has_own_uvs(vertices: &[asterune_render::mesh::Vertex]) -> bool {
    vertices.iter().any(|vertex| vertex.uv2 != [0.0, 0.0])
}

fn settings_of(component: &LightmapsComponent, quality: BakeQuality) -> Settings {
    let samples = component.samples.max(1) as u32;
    Settings {
        texels_per_metre: component.texels_per_metre,
        page_size: component.max_atlas_size.max(64) as u32,
        padding: component.padding.max(0) as u32,
        max_charts: component.max_charts.max(1) as u32,
        bounces: component.bounces.max(1) as u32,
        samples: match quality {
            BakeQuality::Preview => (samples / 4).max(16).min(samples),
            BakeQuality::Production => samples,
        },
    }
}

pub(crate) fn quality_number(quality: BakeQuality) -> f32 {
    f32::from(quality.to_wire())
}

#[derive(Clone, Debug)]
pub(crate) struct LampPictures {
    light: usize,
    cookie: Option<String>,
    profile: Option<String>,
    blurred: bool,
}

fn lights(world: &World) -> (Vec<Light>, Vec<LampPictures>) {
    use asterune_render::render::LightTextureKind;
    let scene = SceneLight::of(&world.lighting);
    let mut lights = Vec::new();
    if scene.sun.y > 0.0 {
        lights.push(Light::Sun {
            direction: scene.sun.normalize(),
            color: scene.key_color,
        });
    }
    let mut sources: Vec<(LightTextureKind, String)> = Vec::new();
    let local = renderer::collect_local_lights(
        world,
        world.lighting.is_realistic(),
        renderer::LightView {
            eye: Vec3::ZERO,
            forward: Vec3::NEG_Z,
        },
        usize::MAX,
        &world.scenario_target_weights(),
        |kind, source| {
            let key = (kind, source.trim().to_owned());
            let index = match sources.iter().position(|known| *known == key) {
                Some(index) => index,
                None => {
                    sources.push(key);
                    sources.len() - 1
                }
            };
            (index < 31).then_some(index as u32)
        },
    );
    let source = |number: u32| {
        let index = number.checked_sub(1)? as usize;
        sources.get(index).map(|(_, source)| source.clone())
    };
    let mut pictures = Vec::new();
    for (light, _) in local {
        let shape = match light.kind {
            LightKind::Point => LampShape::Point,
            LightKind::Spot { angle, .. } => LampShape::Spot {
                cos_outer: (angle.to_radians() * 0.5).cos(),
            },
            LightKind::Surface {
                angle,
                axis_u,
                axis_v,
                ..
            } => LampShape::Surface {
                cos_outer: (angle.to_radians() * 0.5).cos(),
                u: axis_u,
                v: axis_v,
            },
            LightKind::Area {
                axis_u,
                axis_v,
                two_sided,
                ..
            } => LampShape::Area {
                u: axis_u,
                v: axis_v,
                two_sided,
            },
        };
        let wanted = LampPictures {
            light: lights.len(),
            cookie: source(light.textures % 32),
            profile: source(light.textures / 32),
            blurred: matches!(shape, LampShape::Area { .. }),
        };
        if wanted.cookie.is_some() || wanted.profile.is_some() {
            pictures.push(wanted);
        }
        lights.push(Light::Lamp(Lamp {
            position: light.position,
            color: light.color * light.brightness,
            range: light.range,
            facing: light.facing,
            reference: light.reference,
            shape,
            cookie: None,
            profile: None,
        }));
    }
    (lights, pictures)
}

fn light_picture(source: &str, profile: bool) -> Option<Arc<lightmap::Picture>> {
    let image = asterune_engine::lightmaps::light_texture(source, profile)?;
    Some(Arc::new(lightmap::Picture {
        width: image.width(),
        height: image.height(),
        texels: image
            .pixels()
            .map(|pixel| {
                asterune_render::color::srgb_to_linear(
                    Vec3::new(
                        f32::from(pixel[0]),
                        f32::from(pixel[1]),
                        f32::from(pixel[2]),
                    ) / 255.0,
                )
            })
            .collect(),
    }))
}

impl LightmapJob {
    pub(crate) fn load_pictures(&mut self) {
        let mut cache: std::collections::HashMap<(String, bool), Option<Arc<lightmap::Picture>>> =
            std::collections::HashMap::new();
        let mut load = |source: &str, profile: bool| {
            cache
                .entry((source.to_owned(), profile))
                .or_insert_with(|| light_picture(source, profile))
                .clone()
        };
        for wanted in std::mem::take(&mut self.pictures) {
            let cookie = wanted
                .cookie
                .as_deref()
                .and_then(|source| load(source, false));
            let profile = wanted
                .profile
                .as_deref()
                .and_then(|source| load(source, true));
            if let Some(Light::Lamp(lamp)) = self.scene.lights.get_mut(wanted.light) {
                lamp.cookie = cookie.map(|picture| {
                    if wanted.blurred {
                        Arc::new(picture.blurred(16))
                    } else {
                        picture
                    }
                });
                lamp.profile = profile;
            }
        }
        if let Some(radiance) = self.sky.take().and_then(|sky| sky.load()) {
            self.scene.sky_map = Some(Arc::new(lightmap::SkyMap::from_fn(128, radiance)));
        }
    }
}

pub(crate) fn lightmap_bake(job: &LightmapJob, baked: lightmap::Baked) -> LightmapBake {
    let mut objects: Vec<LightmappedObject> = baked
        .objects
        .into_iter()
        .zip(&job.keys)
        .filter_map(|(laid, &(unique_id, source))| {
            let laid = laid.ok()?;
            Some(LightmappedObject {
                unique_id,
                source,
                page: laid.page,
                vertices: laid
                    .vertices
                    .iter()
                    .zip(&laid.uv2)
                    .map(|(vertex, uv2)| LightmapVertex {
                        position: vertex.position.to_array(),
                        normal: vertex.normal.to_array(),
                        uv: vertex.uv.to_array(),
                        uv2: uv2.to_array(),
                        color: vertex.color,
                    })
                    .collect(),
                indices: laid.indices,
            })
        })
        .collect();
    objects.sort_unstable_by_key(|object| object.unique_id);
    LightmapBake {
        inputs: job.inputs,
        quality: job.quality,
        bounces: job.settings.bounces as u8,
        page_size: baked.page_size,
        pages: baked
            .pages
            .into_iter()
            .map(|page| {
                page.into_iter()
                    .map(|texel| {
                        texel.map(|channel| {
                            half::f16::from_f32(if channel.is_finite() { channel } else { 0.0 })
                                .to_bits()
                        })
                    })
                    .collect()
            })
            .collect(),
        objects,
    }
}

/// Current lightmap bake status.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LightmapStatus {
    /// `Enum.BakeState`: 0 not baked, 2 baked, 3 stale.
    state: u8,
    /// Why it is stale or not baked (`inputs`, `missing`, `wrong_kind`),
    /// or empty.
    reason: String,
    pages: usize,
    /// Objects the lightmaps cover.
    objects: usize,
    page_size: u32,
    /// The bake's decoded size in bytes.
    bytes: f64,
    /// "Preview" or "Production", when baked.
    quality: String,
}

impl LightmapStatus {
    pub(crate) fn state(&self) -> u8 {
        self.state
    }

    pub(crate) fn reason(&self) -> &str {
        &self.reason
    }
}

pub(crate) fn lightmap_status(world: &World) -> Option<LightmapStatus> {
    let component = world.lightmaps()?;
    let mut status = LightmapStatus {
        state: baked_lighting::BAKE_STATE_NOT_BAKED,
        reason: String::new(),
        pages: 0,
        objects: 0,
        page_size: 0,
        bytes: 0.0,
        quality: String::new(),
    };
    if component.baked_lighting.trim().is_empty() {
        return Some(status);
    }
    let Some(bake) = baked_lighting::load(&component.baked_lighting) else {
        status.reason = "missing".into();
        return Some(status);
    };
    let Some(bake) = bake.as_lightmaps() else {
        status.reason = "wrong_kind".into();
        return Some(status);
    };
    status.pages = bake.pages.len();
    status.objects = bake.objects.len();
    status.page_size = bake.page_size;
    status.bytes = bake.bytes() as f64;
    status.quality = bake.quality.name().to_owned();
    let now = baked_lighting::lightmap_inputs(world, component, quality_number(bake.quality));
    if now == bake.inputs {
        status.state = baked_lighting::BAKE_STATE_BAKED;
    } else {
        status.state = baked_lighting::BAKE_STATE_STALE;
        status.reason = "inputs".into();
    }
    Some(status)
}

pub(super) struct WrittenLightmaps {
    environment: InstanceId,
    content_id: String,
    bake: Arc<ProbeGridOrCube>,
    objects: usize,
}

impl StudioHost {
    pub(super) fn studio_world(&self) -> Result<World, String> {
        let project = self.project.borrow();
        World::from_instance_arena(RuntimeContext::Studio, project.document().arena().share())
            .map_err(|error| format!("{error:?}"))
    }

    pub(super) fn lightmap_status(&self) -> Option<LightmapStatus> {
        let project = self.project.borrow();
        let arena = project.document().arena();
        arena
            .component_ids(ComponentClass::Environment)
            .iter()
            .find_map(|&id| arena.environment_components(id)?.lightmaps())?;
        lightmap_status(&self.studio_world().ok()?)
    }

    pub(super) fn show_lightmap_pages(&self) -> Result<Vec<String>, String> {
        let world = self.studio_world()?;
        let content = world
            .lightmaps()
            .map(|lightmaps| lightmaps.baked_lighting.clone())
            .filter(|content| !content.trim().is_empty())
            .ok_or_else(|| tr!("lighting.errors.no_lightmaps_baked"))?;
        let bake = baked_lighting::load(&content)
            .ok_or_else(|| tr!("lighting.errors.no_lightmaps_baked"))?;
        let lightmaps = bake
            .as_lightmaps()
            .ok_or_else(|| tr!("lighting.errors.no_lightmaps_baked"))?;
        self.withdraw_images(PAGE_PREFIX);
        let size = lightmaps.page_size;
        Ok(lightmaps
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let key = format!("{PAGE_PREFIX}{index}");
                let picture = super::image_view::Picture {
                    width: size,
                    height: size,
                    hdr: true,
                    texels: page
                        .iter()
                        .map(|texel| texel.map(|bits| half::f16::from_bits(bits).to_f32()))
                        .collect(),
                };
                let label = tr!("lighting.labels.lightmap_page", page = index + 1);
                self.publish_image(&key, &label, picture)
            })
            .collect())
    }

    pub(super) fn bake_lightmaps(
        &self,
        quality: BakeQuality,
        quiet: bool,
    ) -> Result<TaskId, String> {
        if self.project.borrow().is_pending() {
            return Err(self.refuse(&tr!("common.labels.place_loading_progress")));
        }
        let place = self.bake_scene_folder();
        let root = self.assets_root();
        let mut spec = self
            .task(
                "lighting.bakeLightmaps",
                tr!("tasks.titles.baking_lightmaps"),
            )
            .icon("bake")
            .claim("lightmaps")
            .supersede("lighting.bakeLightmaps")
            .writes();
        if quiet {
            spec = spec.detail(tr!("lighting.labels.auto_bake"));
        }
        Ok(self.run_document_task(
            spec,
            move |host: &StudioHost| {
                let world = host.studio_world().map_err(TaskError::failed)?;
                let job = lightmap_job(&world, quality).map_err(TaskError::failed)?;
                let mut job = job;
                Ok(move |ctx: &TaskContext| {
                    job.load_pictures();
                    ctx.stage(tr!("tasks.stages.lighting_texels"));
                    let progress = |fraction: f32| {
                        ctx.progress(fraction * 0.97);
                        !ctx.cancelled()
                    };
                    let baked =
                        lightmap::bake(&job.scene, &job.settings, &progress).map_err(|error| {
                            if ctx.cancelled() {
                                TaskError::Cancelled
                            } else {
                                TaskError::failed(error)
                            }
                        })?;
                    ctx.stage(tr!("tasks.stages.writing_files"));
                    let bake = lightmap_bake(&job, baked);
                    let objects = bake.objects.len();
                    let bytes = baked_lighting::encode_lightmaps(&bake);
                    let content_id = baked_lighting::content_id_for(&place, &bytes);
                    super::lighting::write_bake(&root, &content_id, &bytes)?;
                    ctx.progress(1.0);
                    Ok(WrittenLightmaps {
                        environment: job.environment,
                        content_id,
                        bake: Arc::new(ProbeGridOrCube::Lightmaps(bake)),
                        objects,
                    })
                })
            },
            move |host: &StudioHost, written: WrittenLightmaps| {
                baked_lighting::remember(&written.content_id, written.bake);
                host.withdraw_images(PAGE_PREFIX);
                host.note_written_bake(&written.content_id);
                host.project
                    .borrow_mut()
                    .document_mut()
                    .set_baked_lighting(vec![(
                        (written.environment, ComponentKind::Lightmaps),
                        written.content_id,
                    )])
                    .map_err(|error| TaskError::failed(format!("{error:#}")))?;
                host.announce_document();
                host.assets_changed(None);
                let said = tr!("lighting.messages.lightmaps_baked", count = written.objects);
                host.push(serde_json::json!({ "kind": "output", "text": said }));
                Ok(Commit::said(said))
            },
        ))
    }
}
