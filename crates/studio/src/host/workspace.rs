use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use asterune_engine::{EditorLook, EditorViewPreset, EditorViewport};
use asterune_game_core::HostFailure;
use asterune_game_core::assets::{AssetKind, AssetPath};
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_game_core::serialize::{load_astx, save_astx_subtree};
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};

use crate::document::StudioDocument;
use crate::host::StudioHost;

fn studio_look() -> EditorLook {
    EditorLook {
        studio: true,
        ..EditorLook::default()
    }
}

const SHOWN: [(&str, bool); 5] = [
    ("grid", true),
    ("bounds", true),
    ("lightRanges", false),
    ("soundRanges", false),
    ("navAreas", false),
];

#[derive(Clone, Debug, PartialEq)]
enum Source {
    Asset(AssetPath),
    Object(InstanceId),
}

struct Workspace {
    source: Source,
    view: Option<EditorViewport>,
    built: Option<u64>,
    files: Option<(u64, asterune_platform::time::Instant)>,
    show: BTreeMap<&'static str, bool>,
    look: EditorLook,
    orthographic: bool,
    size: (u32, u32),
    objects: Vec<InstanceId>,
    frame_due: bool,
    shown: Option<String>,
    serial: u64,
}

impl Workspace {
    fn new(source: Source) -> Self {
        Self {
            source,
            view: None,
            built: None,
            files: None,
            show: SHOWN.into_iter().collect(),
            look: studio_look(),
            orthographic: false,
            size: (0, 0),
            objects: Vec::new(),
            frame_due: true,
            shown: None,
            serial: 0,
        }
    }

    fn settings(&self) -> Settings {
        Settings {
            show: self
                .show
                .iter()
                .map(|(name, on)| ((*name).to_owned(), *on))
                .collect(),
            look: Look {
                studio: self.look.studio,
                sun_azimuth: f64::from(self.look.sun_azimuth),
                sun_elevation: f64::from(self.look.sun_elevation),
                hdr: self.look.hdr.clone(),
            },
            orthographic: self.orthographic,
        }
    }

    fn apply(&mut self) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        for (name, on) in &self.show {
            if *name == "grid" {
                view.set_grid_visible(*on);
            } else {
                view.set_shown(name, *on);
            }
        }
        view.set_editor_look(self.look.clone());
        view.set_orthographic(self.orthographic);
        self.shown = None;
    }
}

#[derive(Default)]
pub(crate) struct Workspaces {
    open: RefCell<BTreeMap<u32, Workspace>>,
    next: Cell<u32>,
}

#[derive(Serialize, AstraType, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssetImage {
    /// Map or output name within the asset.
    pub name: String,
    /// Content opened in the 2D view.
    pub source: String,
}

#[derive(Serialize, AstraType, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Look {
    pub studio: bool,
    pub sun_azimuth: f64,
    pub sun_elevation: f64,
    pub hdr: String,
}

#[derive(Serialize, AstraType, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    /// Each Show switch: `grid`, `bounds`, `lightRanges`, `soundRanges`,
    /// `navAreas`.
    pub show: BTreeMap<String, bool>,
    pub look: Look,
    pub orthographic: bool,
}

#[derive(Serialize, AstraType, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Opened {
    pub id: u32,
    pub label: String,
    /// `material`, `textureGraph`, `mesh` (an Object with an editable mesh)
    /// or `object`.
    pub kind: String,
    /// The asset's reference, for a material or graph.
    pub path: Option<String>,
    /// The Object, for a mesh or Object.
    pub object: Option<u64>,
    /// Images associated with the asset, including material maps, graph outputs and object
    /// textures.
    pub images: Vec<AssetImage>,
    pub settings: Settings,
}

#[derive(Serialize, AstraType, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Frame {
    /// The picture (`asterune://generated/…`).
    pub content: String,
    pub width: u32,
    pub height: u32,
    pub eye: [f64; 3],
    pub focus: [f64; 3],
    pub orthographic: bool,
    /// Pictures it wears are still loading: ask again next frame.
    pub loading: bool,
}

#[derive(Deserialize, AstraType)]
struct OpenRequest {
    asset: Option<String>,
    object: Option<u64>,
}

#[derive(Deserialize, AstraType)]
struct IdRequest {
    id: u32,
}

#[derive(Deserialize, AstraType)]
struct RenderRequest {
    id: u32,
    width: u32,
    height: u32,
}

#[derive(Deserialize, AstraType)]
struct CameraRequest {
    id: u32,
    action: String,
    dx: Option<f64>,
    dy: Option<f64>,
    amount: Option<f64>,
    preset: Option<String>,
    orthographic: Option<bool>,
}

#[derive(Deserialize, AstraType)]
struct ShowRequest {
    id: u32,
    name: String,
    on: bool,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct LookRequest {
    id: u32,
    studio: Option<bool>,
    sun_azimuth: Option<f64>,
    sun_elevation: Option<f64>,
    hdr: Option<String>,
}

fn failure(code: &'static str, message: impl ToString) -> HostFailure {
    HostFailure::new(code, message.to_string())
}

fn refused(error: anyhow::Error) -> HostFailure {
    failure("refused", format!("{error:#}"))
}

fn files_time(path: &Path) -> u64 {
    let time = |path: &Path| {
        asterune_platform::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| {
                time.duration_since(asterune_platform::time::UNIX_EPOCH)
                    .ok()
            })
            .map_or(0, |since| since.as_nanos() as u64)
    };
    let mut stamp = time(path);
    if let Ok(entries) = asterune_platform::fs::read_dir(path) {
        for entry in entries.flatten() {
            stamp = stamp.wrapping_mul(31).wrapping_add(time(&entry.path()));
        }
    }
    stamp
}

fn asset_images(root: &Path, path: &AssetPath) -> Vec<AssetImage> {
    match path.kind() {
        AssetKind::Material => asterune_game_core::assets::MaterialAsset::read(&path.join(root))
            .map(|material| {
                material
                    .maps
                    .files()
                    .into_iter()
                    .map(|(map, file)| AssetImage {
                        name: map.to_owned(),
                        source: format!("{}/{file}", path.content_id()),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        AssetKind::TextureGraph => asterune_platform::fs::read(path.join(root))
            .ok()
            .and_then(|bytes| asterune_texture_graph::Graph::parse(&bytes).ok())
            .map(|graph| {
                graph
                    .outputs()
                    .into_iter()
                    .map(|name| AssetImage {
                        source: format!("{}#{name}", path.content_id()),
                        name,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn object_images(document: &StudioDocument, id: InstanceId) -> Vec<AssetImage> {
    let arena = document.arena();
    let mut images: Vec<AssetImage> = Vec::new();
    for each in std::iter::once(id).chain(arena.descendants(id)) {
        let Some(InstanceComponent::Object(object)) = arena.get(each).map(|node| &node.component)
        else {
            continue;
        };
        let Some(surface) = object
            .renderable
            .as_ref()
            .and_then(|look| look.surface.as_ref())
        else {
            continue;
        };
        for (name, source) in surface.maps() {
            if !source.is_empty() && !images.iter().any(|image| image.source == source) {
                images.push(AssetImage {
                    name: name.to_owned(),
                    source: source.to_owned(),
                });
            }
        }
    }
    images
}

fn preview_scene(host: &StudioHost, source: &Source) -> Result<Vec<u8>> {
    match source {
        Source::Asset(path) => {
            let mut scene = StudioDocument::new_scene();
            let ball = scene.insert_object_at(
                Recipe::Ball,
                None,
                Some(&|size: glam::Vec3| glam::Vec3::new(-1.6, size.y / 2.0, 0.0)),
            )?;
            let block = scene.insert_object_at(
                Recipe::Block,
                None,
                Some(&|size: glam::Vec3| glam::Vec3::new(1.6, size.y / 2.0, 0.0)),
            )?;
            scene.use_asset(&host.assets_root(), path, &[ball, block])?;
            scene.to_astx()
        }
        Source::Object(id) => {
            let project = host.project.borrow();
            let document = project.document();
            if document.arena().get(*id).is_none() {
                bail!("This Object is no longer in the scene");
            }
            let copy =
                save_astx_subtree(document.arena(), *id).map_err(|error| anyhow!("{error:?}"))?;
            let source = load_astx(&copy).map_err(|error| anyhow!("{error:?}"))?;
            let top = source
                .iter()
                .find(|node| node.parent.is_none())
                .map(|node| node.id)
                .context("nothing to copy")?;
            let mut arena = load_astx(&StudioDocument::new_scene().to_astx()?)
                .map_err(|error| anyhow!("{error:?}"))?;
            let root = arena
                .iter()
                .find(|node| node.parent.is_none())
                .map(|node| node.id)
                .context("a place has a root")?;
            let world = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .context("a place has a World")?;
            arena
                .graft_subtree(&source, top, world)
                .map_err(|error| anyhow!("{error:?}"))?;
            StudioDocument::from_arena(arena)?.to_astx()
        }
    }
}

const FILES_CHECK: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(250);

impl StudioHost {
    fn workspace_stamp(&self, id: u32, source: &Source) -> Result<u64, HostFailure> {
        match source {
            Source::Asset(path) => {
                let read = self.with_workspace(id, |workspace| Ok(workspace.files))?;
                if let Some((stamp, at)) = read
                    && at.elapsed() < FILES_CHECK
                {
                    return Ok(stamp);
                }
                let stamp = files_time(&path.join(&self.assets_root()));
                self.with_workspace(id, |workspace| {
                    workspace.files = Some((stamp, asterune_platform::time::Instant::now()));
                    Ok(stamp)
                })
            }
            Source::Object(_) => Ok(self.project.borrow().document().revision()),
        }
    }

    fn open_workspace(&self, request: OpenRequest) -> Result<Opened, HostFailure> {
        let (source, label, kind, images) = match (request.asset, request.object) {
            (Some(asset), None) => {
                let path = AssetPath::parse(&asset).map_err(|error| failure("malformed", error))?;
                let kind = match path.kind() {
                    AssetKind::Material => "material",
                    AssetKind::TextureGraph => "textureGraph",
                    other => {
                        return Err(failure(
                            "refused",
                            format!("Open this {} in 2D View", other.label()),
                        ));
                    }
                };
                let root = self.assets_root();
                if !asterune_platform::fs::exists(path.join(&root)) {
                    return Err(failure(
                        "missing",
                        format!("{} is not in the project", path.name()),
                    ));
                }
                let images = asset_images(&root, &path);
                (
                    Source::Asset(path.clone()),
                    path.stem().to_owned(),
                    kind,
                    images,
                )
            }
            (None, Some(id)) => {
                let project = self.project.borrow();
                let document = project.document();
                let node = document
                    .arena()
                    .get(id)
                    .ok_or_else(|| failure("missing", format!("instance {id} does not exist")))?;
                if !matches!(node.component, InstanceComponent::Object(_)) {
                    return Err(failure(
                        "refused",
                        "Select an Object to open in a workspace",
                    ));
                }
                let mesh = crate::document::geometry::geometry_of(document.arena(), id).is_some();
                let label = node.name.clone();
                let images = object_images(document, id);
                (
                    Source::Object(id),
                    label,
                    if mesh { "mesh" } else { "object" },
                    images,
                )
            }
            _ => return Err(failure("malformed", "open takes an asset or an object")),
        };
        let id = {
            let open = self.workspaces.open.borrow();
            open.iter()
                .find(|(_, workspace)| workspace.source == source)
                .map(|(id, _)| *id)
        };
        let id = match id {
            Some(id) => id,
            None => {
                let id = self.workspaces.next.get() + 1;
                self.workspaces.next.set(id);
                self.workspaces
                    .open
                    .borrow_mut()
                    .insert(id, Workspace::new(source.clone()));
                id
            }
        };
        let settings = self.workspaces.open.borrow()[&id].settings();
        Ok(Opened {
            id,
            label,
            kind: kind.to_owned(),
            path: match &source {
                Source::Asset(path) => Some(path.content_id()),
                Source::Object(_) => None,
            },
            object: match source {
                Source::Object(id) => Some(id),
                Source::Asset(_) => None,
            },
            images,
            settings,
        })
    }

    fn with_workspace<T>(
        &self,
        id: u32,
        change: impl FnOnce(&mut Workspace) -> Result<T, HostFailure>,
    ) -> Result<T, HostFailure> {
        let mut open = self.workspaces.open.borrow_mut();
        let workspace = open
            .get_mut(&id)
            .ok_or_else(|| failure("missing", format!("Workspace {id} not found")))?;
        change(workspace)
    }

    fn render_workspace(&self, request: RenderRequest) -> Result<Frame, HostFailure> {
        let size = (request.width.clamp(1, 4096), request.height.clamp(1, 4096));
        let source = self.with_workspace(request.id, |workspace| Ok(workspace.source.clone()))?;
        let stamp = self.workspace_stamp(request.id, &source)?;
        let stale =
            self.with_workspace(request.id, |workspace| Ok(workspace.built != Some(stamp)))?;
        let scene = if stale {
            Some(preview_scene(self, &source).map_err(refused)?)
        } else {
            None
        };
        self.with_workspace(request.id, |workspace| {
            let first = workspace.view.is_none();
            if first {
                workspace.view =
                    Some(EditorViewport::new(size.0, size.1).map_err(refused)?);
                workspace.size = size;
                workspace.apply();
            }
            let view = workspace.view.as_mut().expect("made above");
            if workspace.size != size {
                view.resize(size.0, size.1);
                workspace.size = size;
                workspace.shown = None;
            }
            if let Some(scene) = scene {
                if !first && matches!(&workspace.source, Source::Asset(path) if path.kind() == AssetKind::Material) {
                    view.reload_materials();
                }
                view.set_astx(&scene).map_err(refused)?;
                workspace.built = Some(stamp);
                workspace.shown = None;
                workspace.objects = objects_of(&scene);
            }
            if let Some(content) = workspace.shown.clone() {
                return Ok(frame_answer(view, content, size, false));
            }
            let (mut frame, mut loading) = view.render_loaded().map_err(refused)?;
            if workspace.frame_due {
                workspace.frame_due = false;
                frame_all(view, &workspace.objects);
                (frame, loading) = view.render_loaded().map_err(refused)?;
            }
            workspace.serial += 1;
            let content = format!(
                "{}workspace/{}/{}",
                asterune_engine::GENERATED_SCHEME,
                request.id,
                workspace.serial
            );
            asterune_engine::publish_generated_image(&content, frame.width, frame.height, frame.rgba);
            if let Some(old) = workspace.shown.replace(content.clone()) {
                asterune_engine::retire_generated_image(&old);
            }
            if loading {
                workspace.shown = None;
            }
            Ok(frame_answer(view, content, size, loading))
        })
    }

    fn close_workspace(&self, id: u32) -> bool {
        let closed = self.workspaces.open.borrow_mut().remove(&id);
        if let Some(content) = closed
            .as_ref()
            .and_then(|workspace| workspace.shown.as_ref())
        {
            asterune_engine::retire_generated_image(content);
        }
        closed.is_some()
    }
}

fn frame_answer(view: &EditorViewport, content: String, size: (u32, u32), loading: bool) -> Frame {
    let point = |at: glam::Vec3| [f64::from(at.x), f64::from(at.y), f64::from(at.z)];
    Frame {
        content,
        width: size.0,
        height: size.1,
        eye: point(view.eye()),
        focus: point(view.focus()),
        orthographic: view.orthographic(),
        loading,
    }
}

fn objects_of(scene: &[u8]) -> Vec<InstanceId> {
    load_astx(scene)
        .map(|arena| {
            arena
                .iter()
                .filter(|node| matches!(node.component, InstanceComponent::Object(_)))
                .map(|node| node.id)
                .collect()
        })
        .unwrap_or_default()
}

fn frame_all(view: &mut EditorViewport, objects: &[InstanceId]) {
    view.set_selected(objects.iter().copied());
    view.frame_selected();
    view.settle_camera();
    view.set_selected(std::iter::empty::<InstanceId>());
}

fn camera(workspace: &mut Workspace, request: CameraRequest) -> Result<(), HostFailure> {
    let view = workspace
        .view
        .as_mut()
        .ok_or_else(|| failure("refused", "The workspace has not rendered its first frame"))?;
    let dx = request.dx.unwrap_or(0.0) as f32;
    let dy = request.dy.unwrap_or(0.0) as f32;
    match request.action.as_str() {
        "orbit" => view.orbit(dx, dy),
        "pan" => view.pan(dx, dy),
        "zoom" => view.zoom(-(request.amount.unwrap_or(0.0) as f32) * 90.0),
        "view" => {
            let name = request.preset.as_deref().unwrap_or("");
            let preset = EditorViewPreset::parse(name)
                .ok_or_else(|| failure("malformed", format!("{name:?} is not a view")))?;
            view.set_view_preset(preset);
        }
        "frame" => frame_all(view, &workspace.objects),
        "projection" => {
            workspace.orthographic = request.orthographic.unwrap_or(!workspace.orthographic);
            view.set_orthographic(workspace.orthographic);
        }
        other => {
            return Err(failure(
                "malformed",
                format!("{other:?} is not a camera action"),
            ));
        }
    }
    view.settle_camera();
    workspace.shown = None;
    Ok(())
}

pub(crate) static WORKSPACE: Domain<StudioHost, HostFailure> = Domain {
    name: "Workspace",
    doc: "Opens assets in dedicated views with independent cameras, display options and lighting.",
    source: "crates/studio/src/host/workspace.rs",
    codes: &["malformed", "missing", "refused"],
    operations: &[
        operation!("workspace.open" => "open", "Opens a material or texture graph (asset) or an Object (object) in a workspace; one already open answers the same workspace.", OpenRequest => Opened,
            |host: &StudioHost, request: OpenRequest| host.open_workspace(request), HostFailure::malformed),
        operation!("workspace.render" => "render", "Draws a workspace's view at a size, rebuilt first when its source changed; the last frame again when nothing did.", RenderRequest => Frame,
            |host: &StudioHost, request: RenderRequest| host.render_workspace(request), HostFailure::malformed),
        operation!("workspace.camera" => "camera", "Moves a workspace's camera.", CameraRequest => Nothing,
            |host: &StudioHost, request: CameraRequest| host.with_workspace(request.id, |workspace| camera(workspace, request)).map(|()| Nothing), HostFailure::malformed),
        operation!("workspace.setShow" => "setShow", "Turns one of a workspace's Show switches on or off.", ShowRequest => Settings,
            |host: &StudioHost, request: ShowRequest| host.with_workspace(request.id, |workspace| {
                let Some((name, _)) = SHOWN.iter().find(|(name, _)| *name == request.name) else {
                    return Err(failure("malformed", format!("{:?} is not a Show switch", request.name)));
                };
                workspace.show.insert(name, request.on);
                workspace.apply();
                Ok(workspace.settings())
            }), HostFailure::malformed),
        operation!("workspace.setLook" => "setLook", "Changes a workspace's editor light: studio light, sun angle, HDR sky.", LookRequest => Settings,
            |host: &StudioHost, request: LookRequest| host.with_workspace(request.id, |workspace| {
                let mut look = workspace.look.clone();
                if let Some(studio) = request.studio { look.studio = studio; }
                if let Some(azimuth) = request.sun_azimuth { look.sun_azimuth = azimuth as f32; }
                if let Some(elevation) = request.sun_elevation { look.sun_elevation = elevation as f32; }
                if let Some(hdr) = request.hdr { look.hdr = hdr; }
                workspace.look = look.sane();
                workspace.apply();
                Ok(workspace.settings())
            }), HostFailure::malformed),
        operation!("workspace.close" => "close", "Closes a workspace; false when it was not open.", IdRequest => bool,
            |host: &StudioHost, request: IdRequest| Ok::<_, HostFailure>(host.close_workspace(request.id)), HostFailure::malformed),
    ],
    events: &[],
};

#[cfg(test)]
mod tests;
