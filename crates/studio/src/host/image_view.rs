use asterune_platform::time::SystemTime;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use asterune_game_core::HostFailure;
use asterune_game_core::assets::AssetError;
use asterune_geometry::EditableMesh;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use asterune_texture::view;
use asterune_texture_graph::Unmade;
use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::StudioHost;
use super::subject::GENERATED;

#[cfg(test)]
use asterune_texture::view::to_srgb as linear_to_srgb;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub hdr: bool,
    pub texels: Vec<[f32; 4]>,
}

impl Picture {
    pub fn texel(&self, x: u32, y: u32) -> [f32; 4] {
        self.texels[(y.min(self.height - 1) * self.width + x.min(self.width - 1)) as usize]
    }

    pub fn levels(&self) -> u32 {
        levels(self.width, self.height)
    }

    pub fn mip(&self, level: u32) -> Cow<'_, Picture> {
        let mut picture = Cow::Borrowed(self);
        for _ in 0..level.min(self.levels() - 1) {
            picture = Cow::Owned(picture.halved());
        }
        picture
    }

    fn halved(&self) -> Picture {
        let (width, height, texels) = view::halve(self.width, self.height, self.hdr, &self.texels);
        Picture {
            width,
            height,
            hdr: self.hdr,
            texels,
        }
    }
}

fn levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Picture, String> {
    if asterune_texture::is_dds(bytes) {
        let dds = asterune_texture::Dds::parse(bytes).map_err(|error| format!("{error:?}"))?;
        let rgba = dds
            .decode(0)
            .ok_or_else(|| format!("{:?} DDS pictures cannot be shown", dds.format))?;
        return Ok(Picture {
            width: dds.width,
            height: dds.height,
            hdr: false,
            texels: view::unorm8(&rgba),
        });
    }
    let image = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    let hdr = matches!(
        image.color(),
        image::ColorType::Rgb32F | image::ColorType::Rgba32F
    );
    let (width, height) = (image.width(), image.height());
    let texels = if hdr {
        image.to_rgba32f().pixels().map(|pixel| pixel.0).collect()
    } else {
        view::unorm8(image.to_rgba8().as_raw())
    };
    Ok(Picture {
        width,
        height,
        hdr,
        texels,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Channel {
    Rgb,
    Rgba,
    R,
    G,
    B,
    A,
}

impl Channel {
    fn view(self) -> view::Channel {
        match self {
            Self::Rgb => view::Channel::Rgb,
            Self::Rgba => view::Channel::Rgba,
            Self::R => view::Channel::R,
            Self::G => view::Channel::G,
            Self::B => view::Channel::B,
            Self::A => view::Channel::A,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub channel: Channel,
    pub exposure: f32,
    pub tiled: bool,
}

pub(crate) fn present(picture: &Picture, look: Look, limit: u32) -> (u32, u32, Vec<u8>) {
    view::present(
        picture.width,
        picture.height,
        picture.hdr,
        &picture.texels,
        view::Look {
            channel: look.channel.view(),
            exposure: look.exposure,
            tiled: look.tiled,
        },
        limit,
    )
}

const LINE: [u8; 4] = [255, 255, 255, 210];
const FILL: [u8; 4] = [86, 152, 255, 110];
const PICKED: [u8; 4] = [255, 184, 51, 255];
const SEAM: [u8; 4] = [255, 72, 72, 255];

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct UvLayout {
    pub material: Option<u16>,
    pub channel: asterune_geometry::UvChannel,
    pub faces: Vec<usize>,
    pub edges: Vec<asterune_geometry::EdgeKey>,
    pub vertices: Vec<u32>,
}

pub(crate) fn uv_overlay(
    mesh: &EditableMesh,
    layout: &UvLayout,
    (width, height): (u32, u32),
) -> Vec<u8> {
    let mut raster = view::Raster::new(width, height);
    let to_pixel = |uv: Vec2| [uv.x * width as f32, uv.y * height as f32];
    let edges: HashSet<asterune_geometry::EdgeKey> = layout.edges.iter().copied().collect();
    let faces: HashSet<usize> = layout.faces.iter().copied().collect();
    let vertices: HashSet<u32> = layout.vertices.iter().copied().collect();
    let mut marks = Vec::new();
    let mut corners = Vec::new();
    for (index, face) in mesh.live_faces() {
        if layout
            .material
            .is_some_and(|material| face.material != material)
        {
            continue;
        }
        corners.clear();
        corners.extend(
            face.corners
                .iter()
                .map(|corner| to_pixel(corner.uv_in(layout.channel))),
        );
        if faces.contains(&index) {
            raster.fill_polygon(&corners, FILL);
        }
        let count = corners.len();
        for at in 0..count {
            let (from, to) = (&face.corners[at], &face.corners[(at + 1) % count]);
            let edge = asterune_geometry::EdgeKey::new(from.vertex, to.vertex);
            let (colour, thick) = if edges.contains(&edge) {
                (PICKED, true)
            } else if from.seam {
                (SEAM, true)
            } else {
                (LINE, false)
            };
            raster.line(corners[at], corners[(at + 1) % count], colour, thick);
            if vertices.contains(&from.vertex) {
                marks.push(corners[at]);
            }
        }
    }
    for mark in marks {
        for dy in -2..=2 {
            for dx in -2..=2 {
                raster.blend(
                    mark[0].floor() as i64 + dx,
                    mark[1].floor() as i64 + dy,
                    PICKED,
                );
            }
        }
    }
    raster.pixels
}

pub(crate) fn inside(corners: &[Vec2], point: Vec2) -> bool {
    let mut odd = false;
    let mut j = corners.len().wrapping_sub(1);
    for i in 0..corners.len() {
        let (a, b) = (corners[i], corners[j]);
        if (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            odd = !odd;
        }
        j = i;
    }
    odd
}

pub(crate) const VIEWPORT_KEY: &str = "viewport";

const FILES_KEPT: usize = 6;
const FILE_BYTES_KEPT: usize = 1 << 30;
const MIPS_KEPT: usize = 4;
const PICTURES_KEPT: usize = 8;
const OVERLAYS_KEPT: usize = 4;
const DISPLAY_LIMIT: u32 = 2048;
const OVERLAY_LIMIT: u32 = 2048;
const SYNC_FILE_BYTES: u64 = 256 * 1024;
const SYNC_PIXELS: u64 = 512 * 512;
const SYNC_MIP_TEXELS: usize = 1024 * 1024;
const SYNC_FACES: usize = 4096;

fn overlay_tile((width, height): (u32, u32), scale: Option<f64>, copies: u32) -> (u32, u32) {
    let longest = f64::from(width.max(height) * copies).max(1.0);
    let scale = scale
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0)
        .min(f64::from(OVERLAY_LIMIT) / longest);
    let side = |pixels: u32| ((f64::from(pixels) * scale).round() as u32).max(1);
    (side(width), side(height))
}

fn tile_four(tile: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let row = (width * 4) as usize;
    let mut out = Vec::with_capacity(tile.len() * 4);
    for _ in 0..2 {
        for y in 0..height as usize {
            let line = &tile[y * row..(y + 1) * row];
            out.extend_from_slice(line);
            out.extend_from_slice(line);
        }
    }
    out
}

#[derive(Clone, Debug)]
enum Origin {
    Made(Arc<Picture>),
    File {
        path: Arc<str>,
        modified: Option<SystemTime>,
        graph: bool,
    },
}

impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Made(a), Self::Made(b)) => Arc::ptr_eq(a, b),
            (
                Self::File {
                    path,
                    modified,
                    graph,
                },
                Self::File {
                    path: other_path,
                    modified: other_modified,
                    graph: other_graph,
                },
            ) => path == other_path && modified == other_modified && graph == other_graph,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Facts {
    width: u32,
    height: u32,
    hdr: bool,
}

impl Facts {
    fn of(picture: &Picture) -> Self {
        Self {
            width: picture.width,
            height: picture.height,
            hdr: picture.hdr,
        }
    }

    fn levels(self) -> u32 {
        levels(self.width, self.height)
    }

    fn at(self, level: u32) -> (u32, u32) {
        let level = level.min(self.levels() - 1);
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PictureKey {
    origin: Origin,
    mip: u32,
    channel: Channel,
    exposure: u32,
    tiled: bool,
    limit: u32,
}

#[derive(Clone, Debug)]
struct OverlayKey {
    mesh: Arc<EditableMesh>,
    layout: UvLayout,
    tile: (u32, u32),
    tiled: bool,
}

impl PartialEq for OverlayKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.mesh, &other.mesh)
            && self.layout == other.layout
            && self.tile == other.tile
            && self.tiled == other.tiled
    }
}

#[derive(Clone, Debug)]
struct Drawn {
    content: String,
    width: u32,
    height: u32,
}

enum Job {
    Picture {
        key: PictureKey,
        source: String,
        slot: String,
        token: u64,
    },
    Overlay {
        key: OverlayKey,
        slot: String,
        token: u64,
    },
}

enum Answer {
    Picture(PictureKey, Result<(Drawn, Facts), String>),
    Overlay(OverlayKey, Drawn),
    PictureSkipped(PictureKey),
    OverlaySkipped(OverlayKey),
}

#[derive(Default)]
struct Shared {
    files: Mutex<Vec<(Origin, Arc<Picture>)>>,
    mips: Mutex<Vec<(Origin, u32, Arc<Picture>)>>,
    latest: Mutex<HashMap<String, u64>>,
    serial: AtomicU64,
}

impl Shared {
    fn publish(&self, width: u32, height: u32, rgba: Vec<u8>) -> String {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("{}image-view/{serial}", asterune_engine::GENERATED_SCHEME);
        asterune_engine::publish_generated_image(&id, width, height, rgba);
        id
    }

    fn current(&self, slot: &str, token: u64) -> bool {
        self.latest.lock().map_or(true, |latest| {
            latest.get(slot).is_none_or(|newest| *newest == token)
        })
    }

    fn decoded(&self, origin: &Origin) -> Option<Arc<Picture>> {
        match origin {
            Origin::Made(picture) => Some(Arc::clone(picture)),
            Origin::File { .. } => self
                .files
                .lock()
                .ok()?
                .iter()
                .find(|(kept, _)| kept == origin)
                .map(|(_, picture)| Arc::clone(picture)),
        }
    }

    fn picture(&self, origin: &Origin, source: &str) -> Result<Arc<Picture>, Unmade> {
        if let Some(picture) = self.decoded(origin) {
            return Ok(picture);
        }
        let Origin::File { path, graph, .. } = origin else {
            unreachable!("a made picture is always at hand");
        };
        let picture = if *graph {
            let bytes = asterune_game_core::assets::read_content(
                source,
                asterune_game_core::assets::AssetKind::Image,
            )
            .map_err(|error| match Unmade::from(error) {
                Unmade::Failed(error) => Unmade::Failed(format!("{source}: {error}")),
                Unmade::Later => Unmade::Later,
            })?;
            let picture = asterune_texture_graph::decode(&bytes)
                .map_err(|error| format!("{source}: {error}"))?;
            super::texture_graph::view_picture(&picture)
        } else {
            let bytes = asterune_platform::fs::read(&**path)
                .map_err(|error| format!("{source}: {error}"))?;
            decode(&bytes).map_err(|error| format!("{source}: {error}"))?
        };
        let picture = Arc::new(picture);
        if let Ok(mut files) = self.files.lock() {
            files.retain(|(kept, _)| kept != origin);
            files.insert(0, (origin.clone(), Arc::clone(&picture)));
            let mut bytes = 0;
            let mut count = 0;
            files.retain(|(_, kept)| {
                bytes += kept.texels.len() * 16;
                count += 1;
                count == 1 || (count <= FILES_KEPT && bytes <= FILE_BYTES_KEPT)
            });
        }
        Ok(picture)
    }

    fn mip(&self, origin: &Origin, level: u32) -> Option<Arc<Picture>> {
        self.mips
            .lock()
            .ok()?
            .iter()
            .find(|(kept, at, _)| kept == origin && *at == level)
            .map(|(_, _, picture)| Arc::clone(picture))
    }

    fn level(&self, origin: &Origin, full: &Arc<Picture>, level: u32) -> Arc<Picture> {
        if level == 0 {
            return Arc::clone(full);
        }
        if let Some(picture) = self.mip(origin, level) {
            return picture;
        }
        let picture = Arc::new(full.mip(level).into_owned());
        if let Ok(mut mips) = self.mips.lock() {
            mips.insert(0, (origin.clone(), level, Arc::clone(&picture)));
            mips.truncate(MIPS_KEPT);
        }
        picture
    }

    fn make_picture(&self, key: &PictureKey, source: &str) -> Result<(Drawn, Facts), Unmade> {
        let full = self.picture(&key.origin, source)?;
        let facts = Facts::of(&full);
        let level = key.mip.min(facts.levels() - 1);
        let picture = self.level(&key.origin, &full, level);
        let look = Look {
            channel: key.channel,
            exposure: f32::from_bits(key.exposure),
            tiled: key.tiled,
        };
        let (width, height, rgba) = present(&picture, look, key.limit);
        let content = self.publish(width, height, rgba);
        Ok((
            Drawn {
                content,
                width,
                height,
            },
            facts,
        ))
    }

    fn make_overlay(&self, key: &OverlayKey) -> Drawn {
        let tile = key.tile;
        let layout = uv_overlay(&key.mesh, &key.layout, tile);
        let (rgba, (width, height)) = if key.tiled {
            (tile_four(&layout, tile), (tile.0 * 2, tile.1 * 2))
        } else {
            (layout, tile)
        };
        Drawn {
            content: self.publish(width, height, rgba),
            width,
            height,
        }
    }
}

struct Workers {
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
}

impl Workers {
    fn start(shared: &Arc<Shared>) -> Self {
        let (jobs, queue) = std::sync::mpsc::channel::<Job>();
        let (answer, answers) = std::sync::mpsc::channel();
        let shared = Arc::clone(shared);
        asterune_platform::thread::serve("image-view", 2, queue, move |job| {
            let made = match job {
                Job::Picture {
                    key,
                    source,
                    slot,
                    token,
                } => {
                    if shared.current(&slot, token) {
                        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            shared.make_picture(&key, &source)
                        }))
                        .unwrap_or_else(|_| {
                            Err(Unmade::Failed(format!("failed to read {source}")))
                        });
                        match made {
                            Ok(made) => Answer::Picture(key, Ok(made)),
                            Err(Unmade::Failed(error)) => Answer::Picture(key, Err(error)),
                            Err(Unmade::Later) => Answer::PictureSkipped(key),
                        }
                    } else {
                        Answer::PictureSkipped(key)
                    }
                }
                Job::Overlay { key, slot, token } => {
                    if shared.current(&slot, token) {
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            shared.make_overlay(&key)
                        })) {
                            Ok(drawn) => Answer::Overlay(key, drawn),
                            Err(_) => Answer::OverlaySkipped(key),
                        }
                    } else {
                        Answer::OverlaySkipped(key)
                    }
                }
            };
            answer.send(made).is_ok()
        });
        Self { jobs, answers }
    }
}

#[derive(Default)]
struct Slot {
    asked: Option<PictureKey>,
    token: u64,
    picture: Option<(Origin, Drawn)>,
    overlay_asked: Option<OverlayKey>,
    overlay_token: u64,
    overlay: Option<(Arc<EditableMesh>, Drawn)>,
}

#[derive(Default)]
pub(crate) struct ImageLibrary {
    generated: RefCell<BTreeMap<String, (String, Arc<Picture>)>>,
    making: RefCell<BTreeMap<String, String>>,
    shared: Arc<Shared>,
    workers: RefCell<Option<Workers>>,
    facts: RefCell<Vec<(Origin, Facts)>>,
    pictures: RefCell<Vec<(PictureKey, Drawn, Facts)>>,
    overlays: RefCell<Vec<(OverlayKey, Drawn)>>,
    pending_pictures: RefCell<Vec<PictureKey>>,
    pending_overlays: RefCell<Vec<OverlayKey>>,
    failed: RefCell<Vec<(PictureKey, String)>>,
    slots: RefCell<BTreeMap<String, Slot>>,
    capture: RefCell<
        Option<(
            std::sync::mpsc::Receiver<Result<asterune_engine::remote::Pixels, String>>,
            [f32; 4],
        )>,
    >,
}

impl ImageLibrary {
    fn send(&self, job: Job) -> bool {
        let mut workers = self.workers.borrow_mut();
        let workers = workers.get_or_insert_with(|| Workers::start(&self.shared));
        workers.jobs.send(job).is_ok()
    }

    fn receive(&self) {
        let answers: Vec<Answer> = match self.workers.borrow().as_ref() {
            Some(workers) => workers.answers.try_iter().collect(),
            None => return,
        };
        for answer in answers {
            match answer {
                Answer::Picture(key, made) => {
                    self.pending_pictures
                        .borrow_mut()
                        .retain(|pending| *pending != key);
                    match made {
                        Ok((drawn, facts)) => self.keep_picture(key, drawn, facts),
                        Err(error) => {
                            let mut failed = self.failed.borrow_mut();
                            failed.insert(0, (key, error));
                            failed.truncate(8);
                        }
                    }
                }
                Answer::Overlay(key, drawn) => {
                    self.pending_overlays
                        .borrow_mut()
                        .retain(|pending| *pending != key);
                    self.keep_overlay(key, drawn);
                }
                Answer::PictureSkipped(key) => {
                    self.pending_pictures
                        .borrow_mut()
                        .retain(|pending| *pending != key);
                }
                Answer::OverlaySkipped(key) => {
                    self.pending_overlays
                        .borrow_mut()
                        .retain(|pending| *pending != key);
                }
            }
        }
    }

    /// Whether `content` shows in a slot now (and so must not be let go).
    fn in_use(&self, content: &str) -> bool {
        self.slots.borrow().values().any(|slot| {
            slot.picture
                .as_ref()
                .is_some_and(|(_, drawn)| drawn.content == content)
                || slot
                    .overlay
                    .as_ref()
                    .is_some_and(|(_, drawn)| drawn.content == content)
        })
    }

    fn keep_picture(&self, key: PictureKey, drawn: Drawn, facts: Facts) {
        self.note_facts(&key.origin, facts);
        let mut pictures = self.pictures.borrow_mut();
        pictures.insert(0, (key, drawn, facts));
        while pictures.len() > PICTURES_KEPT {
            let Some(at) = pictures
                .iter()
                .rposition(|(_, drawn, _)| !self.in_use(&drawn.content))
            else {
                break;
            };
            let (_, drawn, _) = pictures.remove(at);
            asterune_engine::retire_generated_image(&drawn.content);
        }
    }

    fn keep_overlay(&self, key: OverlayKey, drawn: Drawn) {
        let mut overlays = self.overlays.borrow_mut();
        overlays.insert(0, (key, drawn));
        while overlays.len() > OVERLAYS_KEPT {
            let Some(at) = overlays
                .iter()
                .rposition(|(_, drawn)| !self.in_use(&drawn.content))
            else {
                break;
            };
            let (_, drawn) = overlays.remove(at);
            asterune_engine::retire_generated_image(&drawn.content);
        }
    }

    fn picture(&self, key: &PictureKey) -> Option<(Drawn, Facts)> {
        let mut pictures = self.pictures.borrow_mut();
        let at = pictures.iter().position(|(kept, _, _)| kept == key)?;
        let entry = pictures.remove(at);
        let found = (entry.1.clone(), entry.2);
        pictures.insert(0, entry);
        Some(found)
    }

    fn overlay(&self, key: &OverlayKey) -> Option<Drawn> {
        let mut overlays = self.overlays.borrow_mut();
        let at = overlays.iter().position(|(kept, _)| kept == key)?;
        let entry = overlays.remove(at);
        let found = entry.1.clone();
        overlays.insert(0, entry);
        Some(found)
    }

    fn note_facts(&self, origin: &Origin, facts: Facts) {
        if matches!(origin, Origin::Made(_)) {
            return;
        }
        let mut known = self.facts.borrow_mut();
        known.retain(|(kept, _)| kept != origin);
        known.insert(0, (origin.clone(), facts));
        known.truncate(32);
    }

    fn facts(&self, origin: &Origin) -> Option<Facts> {
        if let Some((_, facts)) = self.facts.borrow().iter().find(|(kept, _)| kept == origin) {
            return Some(*facts);
        }
        let facts = match origin {
            Origin::Made(picture) => Facts::of(picture),
            Origin::File { graph: true, .. } => {
                return self
                    .shared
                    .decoded(origin)
                    .map(|picture| Facts::of(&picture));
            }
            Origin::File { path, .. } => match self.shared.decoded(origin) {
                Some(picture) => Facts::of(&picture),
                None => header_facts(path)?,
            },
        };
        self.note_facts(origin, facts);
        Some(facts)
    }

    fn prune(&self) {
        let generated = self.generated.borrow();
        let live = |origin: &Origin| match origin {
            Origin::Made(picture) => generated
                .values()
                .any(|(_, published)| Arc::ptr_eq(published, picture)),
            Origin::File { .. } => true,
        };
        let mut gone = Vec::new();
        self.pictures.borrow_mut().retain(|(key, drawn, _)| {
            live(&key.origin) || {
                gone.push(drawn.content.clone());
                false
            }
        });
        self.failed
            .borrow_mut()
            .retain(|(key, _)| live(&key.origin));
        if let Ok(mut mips) = self.shared.mips.lock() {
            mips.retain(|(origin, _, _)| live(origin));
        }
        drop(generated);
        for content in gone {
            if !self.in_use(&content) {
                asterune_engine::retire_generated_image(&content);
            }
        }
    }

    fn release(&self) {
        self.slots.borrow_mut().clear();
        for (_, drawn, _) in self.pictures.borrow_mut().drain(..) {
            asterune_engine::retire_generated_image(&drawn.content);
        }
        for (_, drawn) in self.overlays.borrow_mut().drain(..) {
            asterune_engine::retire_generated_image(&drawn.content);
        }
    }
}

fn header_facts(path: &str) -> Option<Facts> {
    let file = asterune_platform::fs::File::open(path).ok()?;
    let mut reader = image::ImageReader::new(std::io::BufReader::new(file));
    if let Ok(format) = image::ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    let reader = reader.with_guessed_format().ok()?;
    match reader.format() {
        Some(format) => {
            let hdr = matches!(
                format,
                image::ImageFormat::Hdr | image::ImageFormat::OpenExr
            );
            let (width, height) = reader.into_dimensions().ok()?;
            Some(Facts { width, height, hdr })
        }
        None => {
            let bytes = asterune_platform::fs::read(path).ok()?;
            let dds = asterune_texture::Dds::parse(&bytes).ok()?;
            Some(Facts {
                width: dds.width,
                height: dds.height,
                hdr: false,
            })
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
pub(crate) struct ImageSource {
    /// `asset://…`, `generated://<key>` or `viewport://frame`.
    pub source: String,
    pub label: String,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ShowRequest {
    source: String,
    slot: String,
    mip: Option<u32>,
    channel: Channel,
    exposure: f64,
    tiled: bool,
    uvs: Option<u64>,
    material: Option<u16>,
    faces: Option<Vec<u64>>,
    edges: Option<Vec<[u32; 2]>>,
    vertices: Option<Vec<u32>>,
    uv_channel: Option<String>,
    uv_scale: Option<f64>,
    limit: Option<u32>,
}

#[derive(Default, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shown {
    /// The interface image to draw.
    pub content: String,
    pub width: u32,
    pub height: u32,
    /// The mip level's own size (0 while not yet known).
    pub source_width: u32,
    pub source_height: u32,
    pub mips: u32,
    pub mip: u32,
    pub hdr: bool,
    /// The UV layout over it, the same size.
    pub overlay: Option<String>,
    /// True when the image and UV layout are ready. Poll again while the slot displays its previous
    /// contents.
    pub ready: bool,
}

#[derive(Deserialize, AstraType)]
struct PixelRequest {
    source: String,
    mip: Option<u32>,
    x: u32,
    y: u32,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PixelValue {
    pub x: u32,
    pub y: u32,
    /// As stored: 0..1 for 8-bit images, linear for HDR.
    pub rgba: [f64; 4],
    /// `#rrggbbaa`, for 8-bit images.
    pub hex: Option<String>,
}

#[derive(Deserialize, AstraType)]
struct MaterialsRequest {
    id: u64,
}

/// One material of a mesh: its faces and the picture its colour comes from.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MeshMaterial {
    pub index: u16,
    pub faces: u32,
    /// Optional color map.
    pub texture: Option<String>,
}

fn unreadable(unmade: Unmade) -> HostFailure {
    HostFailure::new(
        "unreadable",
        match unmade {
            Unmade::Later => AssetError::StillMaking.to_string(),
            Unmade::Failed(error) => error,
        },
    )
}

impl StudioHost {
    pub(crate) fn publish_image(&self, key: &str, label: &str, picture: Picture) -> String {
        self.images.making.borrow_mut().remove(key);
        self.images
            .generated
            .borrow_mut()
            .insert(key.to_owned(), (label.to_owned(), Arc::new(picture)));
        self.images.prune();
        format!("{GENERATED}{key}")
    }

    pub(crate) fn announce_image(&self, key: &str, label: &str) -> String {
        self.images
            .making
            .borrow_mut()
            .insert(key.to_owned(), label.to_owned());
        format!("{GENERATED}{key}")
    }

    pub(crate) fn withdraw_images(&self, prefix: &str) {
        self.images
            .making
            .borrow_mut()
            .retain(|key, _| !key.starts_with(prefix));
        self.images
            .generated
            .borrow_mut()
            .retain(|key, _| !key.starts_with(prefix));
        self.images.prune();
    }

    fn origin_of(&self, source: &str) -> Result<Origin, HostFailure> {
        if let Some(key) = source.strip_prefix(GENERATED) {
            return self
                .images
                .generated
                .borrow()
                .get(key)
                .map(|(_, picture)| Origin::Made(Arc::clone(picture)))
                .ok_or_else(|| HostFailure::new("missing", format!("Image not found: {source}")));
        }
        let (asset, path) = asterune_game_core::assets::resolve_content(source)
            .map_err(|error| HostFailure::new("missing", format!("{source}: {error}")))?;
        let modified = asterune_platform::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok();
        Ok(Origin::File {
            path: path.to_string_lossy().into(),
            modified,
            graph: asset.kind() == asterune_game_core::assets::AssetKind::TextureGraph,
        })
    }

    fn image_sources(&self) -> Vec<ImageSource> {
        let mut sources = Vec::new();
        let generated = self.images.generated.borrow();
        let making = self.images.making.borrow();
        let named = generated.iter().map(|(key, (label, _))| (key, label));
        for (key, label) in named.chain(
            making
                .iter()
                .filter(|(key, _)| !generated.contains_key(*key)),
        ) {
            sources.push(ImageSource {
                source: format!("{GENERATED}{key}"),
                label: label.clone(),
            });
        }
        sources
    }

    fn capture_viewport(&self) -> bool {
        let Some(rect) = self.viewport_rect() else {
            return false;
        };
        let (sender, answer) = std::sync::mpsc::channel();
        asterune_engine::remote::request_screenshot(move |result| {
            let _ = sender.send(result);
        });
        *self.images.capture.borrow_mut() = Some((answer, rect));
        true
    }

    pub(super) fn pump_image_capture(&self) {
        self.images.receive();
        let answer = match self
            .images
            .capture
            .borrow()
            .as_ref()
            .map(|(answer, _)| answer.try_recv())
        {
            Some(Ok(answer)) => answer,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => return,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Err(String::new()),
        };
        let Some((_, rect)) = self.images.capture.borrow_mut().take() else {
            return;
        };
        if let Ok(pixels) = answer
            && let Some(picture) = crop_frame(&pixels, rect)
        {
            self.publish_image(VIEWPORT_KEY, "Viewport", picture);
        }
    }

    fn quick(&self, key: &PictureKey, facts: Option<Facts>) -> bool {
        let Some(facts) = facts else {
            return false;
        };
        let decoded = match &key.origin {
            Origin::Made(_) => true,
            Origin::File { path, graph, .. } => {
                self.images.shared.decoded(&key.origin).is_some()
                    || (!graph
                        && asterune_platform::fs::metadata(&**path)
                            .is_ok_and(|meta| meta.len() <= SYNC_FILE_BYTES))
            }
        };
        let level = key.mip.min(facts.levels() - 1);
        let mip_ready = level == 0
            || (facts.width as usize) * (facts.height as usize) <= SYNC_MIP_TEXELS
            || self.images.shared.mip(&key.origin, level).is_some();
        let (width, height) = facts.at(level);
        let scale = (width.max(height) as f32 / key.limit.max(1) as f32).max(1.0);
        let copies = if key.tiled { 4 } else { 1 };
        let pixels = (width as f32 / scale) as u64 * (height as f32 / scale) as u64 * copies;
        decoded && mip_ready && pixels <= SYNC_PIXELS
    }

    fn picture_for(
        &self,
        key: &PictureKey,
        source: &str,
        slot: &str,
        facts: Option<Facts>,
    ) -> Result<Option<(Drawn, Facts)>, HostFailure> {
        let token = {
            let mut slots = self.images.slots.borrow_mut();
            let entry = slots.entry(slot.to_owned()).or_default();
            if entry.asked.as_ref() != Some(key) {
                entry.asked = Some(key.clone());
                entry.token += 1;
                if let Ok(mut latest) = self.images.shared.latest.lock() {
                    latest.insert(slot.to_owned(), entry.token);
                }
            }
            entry.token
        };
        if let Some(found) = self.images.picture(key) {
            return Ok(Some(found));
        }
        if let Some((_, error)) = self
            .images
            .failed
            .borrow()
            .iter()
            .find(|(failed, _)| failed == key)
        {
            return Err(HostFailure::new("unreadable", error.clone()));
        }
        if self.quick(key, facts) {
            let (drawn, facts) = self
                .images
                .shared
                .make_picture(key, source)
                .map_err(unreadable)?;
            self.images.keep_picture(key.clone(), drawn.clone(), facts);
            return Ok(Some((drawn, facts)));
        }
        if !self.images.pending_pictures.borrow().contains(key)
            && self.images.send(Job::Picture {
                key: key.clone(),
                source: source.to_owned(),
                slot: slot.to_owned(),
                token,
            })
        {
            self.images.pending_pictures.borrow_mut().push(key.clone());
        }
        Ok(None)
    }

    fn overlay_for(&self, key: &OverlayKey, slot: &str) -> Option<Drawn> {
        let name = format!("{slot}-uvs");
        let token = {
            let mut slots = self.images.slots.borrow_mut();
            let entry = slots.entry(slot.to_owned()).or_default();
            if entry.overlay_asked.as_ref() != Some(key) {
                entry.overlay_asked = Some(key.clone());
                entry.overlay_token += 1;
                if let Ok(mut latest) = self.images.shared.latest.lock() {
                    latest.insert(name.clone(), entry.overlay_token);
                }
            }
            entry.overlay_token
        };
        if let Some(found) = self.images.overlay(key) {
            return Some(found);
        }
        if key.mesh.faces.len() <= SYNC_FACES {
            let drawn = self.images.shared.make_overlay(key);
            self.images.keep_overlay(key.clone(), drawn.clone());
            return Some(drawn);
        }
        if !self.images.pending_overlays.borrow().contains(key)
            && self.images.send(Job::Overlay {
                key: key.clone(),
                slot: name,
                token,
            })
        {
            self.images.pending_overlays.borrow_mut().push(key.clone());
        }
        None
    }

    fn show_image(&self, request: ShowRequest) -> Result<Shown, HostFailure> {
        self.images.receive();
        let making = request
            .source
            .strip_prefix(GENERATED)
            .is_some_and(|key| self.images.making.borrow().contains_key(key));
        if making {
            return Ok(Shown::default());
        }
        let origin = self.origin_of(&request.source)?;
        let key = PictureKey {
            origin: origin.clone(),
            mip: request.mip.unwrap_or(0),
            channel: request.channel,
            exposure: (request.exposure as f32).to_bits(),
            tiled: request.tiled,
            limit: request
                .limit
                .unwrap_or(DISPLAY_LIMIT)
                .clamp(1, DISPLAY_LIMIT),
        };
        let facts = self.images.facts(&origin);
        let made = self.picture_for(&key, &request.source, &request.slot, facts)?;
        let facts = made.as_ref().map(|(_, facts)| *facts).or(facts);
        let mut ready = made.is_some();
        let picture = match made {
            Some((drawn, _)) => {
                if let Some(slot) = self.images.slots.borrow_mut().get_mut(&request.slot) {
                    slot.picture = Some((origin.clone(), drawn.clone()));
                }
                Some(drawn)
            }
            None => self
                .images
                .slots
                .borrow()
                .get(&request.slot)
                .and_then(|slot| slot.picture.clone())
                .filter(|(shown, _)| *shown == origin)
                .map(|(_, drawn)| drawn),
        };
        let overlay = match (request.uvs, facts) {
            (Some(id), Some(facts)) => {
                let mesh = {
                    let project = self.project.borrow();
                    let document = project.document();
                    let geometry = crate::document::geometry::geometry_of(document.arena(), id)
                        .ok_or_else(|| {
                            HostFailure::new("refused", "The selected Object has no editable mesh")
                        })?;
                    Arc::clone(geometry.shared_mesh())
                };
                let channel = match request.uv_channel.as_deref() {
                    None => asterune_geometry::UvChannel::Texture,
                    Some(name) => asterune_geometry::UvChannel::named(name).ok_or_else(|| {
                        HostFailure::new("malformed", format!("no UV channel {name}"))
                    })?,
                };
                let layout = UvLayout {
                    material: request.material,
                    channel,
                    faces: request
                        .faces
                        .unwrap_or_default()
                        .into_iter()
                        .map(|face| face as usize)
                        .collect(),
                    edges: request
                        .edges
                        .unwrap_or_default()
                        .into_iter()
                        .map(|[a, b]| asterune_geometry::EdgeKey::new(a, b))
                        .collect(),
                    vertices: request.vertices.unwrap_or_default(),
                };
                let copies = if request.tiled { 2 } else { 1 };
                let level = facts.at(key.mip);
                let overlay_key = OverlayKey {
                    mesh: Arc::clone(&mesh),
                    layout,
                    tile: overlay_tile(level, request.uv_scale, copies),
                    tiled: request.tiled,
                };
                match self.overlay_for(&overlay_key, &request.slot) {
                    Some(drawn) => {
                        if let Some(slot) = self.images.slots.borrow_mut().get_mut(&request.slot) {
                            slot.overlay = Some((mesh, drawn.clone()));
                        }
                        Some(drawn.content)
                    }
                    None => {
                        ready = false;
                        self.images
                            .slots
                            .borrow()
                            .get(&request.slot)
                            .and_then(|slot| slot.overlay.clone())
                            .filter(|(shown, _)| Arc::ptr_eq(shown, &mesh))
                            .map(|(_, drawn)| drawn.content)
                    }
                }
            }
            (Some(_), None) => {
                ready = false;
                None
            }
            (None, _) => None,
        };
        let mips = facts.map_or(1, Facts::levels);
        let mip = key.mip.min(mips - 1);
        let (source_width, source_height) = facts.map_or((0, 0), |facts| facts.at(mip));
        let (content, width, height) = picture.map_or_else(
            || (String::new(), source_width, source_height),
            |drawn| (drawn.content, drawn.width, drawn.height),
        );
        Ok(Shown {
            content,
            width,
            height,
            source_width,
            source_height,
            mips,
            mip,
            hdr: facts.is_some_and(|facts| facts.hdr),
            overlay,
            ready,
        })
    }

    fn pixel_value(&self, request: PixelRequest) -> Result<PixelValue, HostFailure> {
        self.images.receive();
        let origin = self.origin_of(&request.source)?;
        let busy = || {
            self.images
                .pending_pictures
                .borrow()
                .iter()
                .any(|pending| pending.origin == origin)
        };
        let still =
            || HostFailure::new("missing", format!("{} is still being read", request.source));
        let shared = &self.images.shared;
        let full = match shared.decoded(&origin) {
            Some(full) => full,
            None if busy() => return Err(still()),
            None => shared
                .picture(&origin, &request.source)
                .map_err(unreadable)?,
        };
        let level = request.mip.unwrap_or(0).min(full.levels() - 1);
        let picture = match shared.mip(&origin, level) {
            _ if level == 0 => full,
            Some(picture) => picture,
            None if busy() => return Err(still()),
            None => shared.level(&origin, &full, level),
        };
        if request.x >= picture.width || request.y >= picture.height {
            return Err(HostFailure::new(
                "refused",
                "Pixel coordinates outside the image",
            ));
        }
        let texel = picture.texel(request.x, request.y);
        let hex = (!picture.hdr).then(|| {
            texel
                .iter()
                .map(|channel| format!("{:02x}", (channel * 255.0).round() as u8))
                .collect::<String>()
        });
        Ok(PixelValue {
            x: request.x,
            y: request.y,
            rgba: texel.map(f64::from),
            hex: hex.map(|hex| format!("#{hex}")),
        })
    }

    fn mesh_materials(&self, id: u64) -> Vec<MeshMaterial> {
        let project = self.project.borrow();
        let document = project.document();
        let Some(geometry) = crate::document::geometry::geometry_of(document.arena(), id) else {
            return Vec::new();
        };
        let texture = document
            .arena()
            .object(id)
            .and_then(|object| object.renderable.as_ref())
            .and_then(|renderable| {
                renderable
                    .surface
                    .as_ref()
                    .map(|surface| surface.color_map.clone())
                    .filter(|map| !map.trim().is_empty())
                    .or_else(|| renderable.texture.as_deref().map(str::to_owned))
            });
        let mut counts: BTreeMap<u16, u32> = BTreeMap::new();
        for (_, face) in geometry.mesh().live_faces() {
            *counts.entry(face.material).or_default() += 1;
        }
        counts
            .into_iter()
            .map(|(index, faces)| MeshMaterial {
                index,
                faces,
                texture: texture.clone(),
            })
            .collect()
    }
}

fn crop_frame(
    (width, height, rgba): &asterune_engine::remote::Pixels,
    rect: [f32; 4],
) -> Option<Picture> {
    let x0 = (rect[0].max(0.0) as u32).min(*width);
    let y0 = (rect[1].max(0.0) as u32).min(*height);
    let x1 = ((rect[0] + rect[2]).max(0.0) as u32).min(*width);
    let y1 = ((rect[1] + rect[3]).max(0.0) as u32).min(*height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut rows = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let start = ((y * width + x0) * 4) as usize;
        rows.extend_from_slice(&rgba[start..start + ((x1 - x0) * 4) as usize]);
    }
    Some(Picture {
        width: x1 - x0,
        height: y1 - y0,
        hdr: false,
        texels: view::unorm8(&rows),
    })
}

pub(crate) static IMAGE_VIEW: Domain<StudioHost, HostFailure> = Domain {
    name: "ImageView",
    doc: "Inspects image channels, mip levels and pixel values with an optional UV overlay.",
    source: "crates/studio/src/host/image_view.rs",
    codes: &["malformed", "missing", "unreadable", "refused"],
    operations: &[
        operation!("image.sources" => "sources", "Images other tools made, and the viewport, to show.", () => Vec<ImageSource>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.image_sources()), HostFailure::malformed),
        operation!("image.show" => "show", "Shows a source as asked: the interface image to draw (made on a worker when large: ask again until ready).", ShowRequest => Shown,
            |host: &StudioHost, request: ShowRequest| host.show_image(request), HostFailure::malformed),
        operation!("image.pixel" => "pixel", "One pixel's value, as stored.", PixelRequest => PixelValue,
            |host: &StudioHost, request: PixelRequest| host.pixel_value(request), HostFailure::malformed),
        operation!("image.materials" => "materials", "A mesh's materials: faces and colour map each.", MaterialsRequest => Vec<MeshMaterial>,
            |host: &StudioHost, request: MaterialsRequest| Ok::<_, HostFailure>(host.mesh_materials(request.id)), HostFailure::malformed),
        operation!("image.capture" => "capture", "Captures the viewport as drawn now, as generated://viewport (a frame later).", () => bool,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.capture_viewport()), HostFailure::malformed),
        operation!("image.release" => "release", "Lets the panel's pictures go.", () => Nothing,
            |host: &StudioHost, (): ()| {
                host.images.release();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
    ],
    events: &[],
};

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_geometry::{Corner, Face};
    use glam::Vec3;

    fn checker() -> Picture {
        let row = [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 0.5],
        ];
        let mut texels = row.to_vec();
        texels.extend([[0.0, 0.0, 0.0, 1.0]; 4]);
        Picture {
            width: 4,
            height: 2,
            hdr: false,
            texels,
        }
    }

    fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        rgba[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn channels_show_one_component_as_grey() {
        let look = |channel| Look {
            channel,
            exposure: 0.0,
            tiled: false,
        };
        let (width, _, rgb) = present(&checker(), look(Channel::Rgb), 64);
        assert_eq!(pixel(&rgb, width, 0, 0), [255, 0, 0, 255]);
        let (_, _, green) = present(&checker(), look(Channel::G), 64);
        assert_eq!(
            pixel(&green, width, 1, 0),
            [255, 255, 255, 255],
            "green's G is full"
        );
        assert_eq!(
            pixel(&green, width, 0, 0),
            [0, 0, 0, 255],
            "red's G is none"
        );
        let (_, _, alpha) = present(&checker(), look(Channel::A), 64);
        assert_eq!(
            pixel(&alpha, width, 3, 0),
            [128, 128, 128, 255],
            "half alpha as mid grey"
        );
    }

    #[test]
    fn exposure_doubles_linear_light_per_stop() {
        let grey = Picture {
            width: 1,
            height: 1,
            hdr: true,
            texels: vec![[0.18, 0.18, 0.18, 1.0]],
        };
        let shown = |exposure| {
            present(
                &grey,
                Look {
                    channel: Channel::Rgb,
                    exposure,
                    tiled: false,
                },
                8,
            )
            .2[0]
        };
        let expected = |linear: f32| (linear_to_srgb(linear) * 255.0).round() as u8;
        assert_eq!(shown(0.0), expected(0.18));
        assert_eq!(shown(1.0), expected(0.36));
        assert_eq!(shown(-2.0), expected(0.045));
        let bright = Picture {
            width: 1,
            height: 1,
            hdr: true,
            texels: vec![[6.0, 6.0, 6.0, 1.0]],
        };
        assert_eq!(
            present(
                &bright,
                Look {
                    channel: Channel::Rgb,
                    exposure: -3.0,
                    tiled: false
                },
                8
            )
            .2[0],
            expected(0.75)
        );
    }

    #[test]
    fn mip_chain_halves_to_one_pixel_in_linear_space() {
        let picture = checker();
        assert_eq!(picture.levels(), 3);
        let half = picture.mip(1);
        assert_eq!((half.width, half.height), (2, 1));
        let expected = linear_to_srgb(0.25);
        assert!(
            (half.texels[0][0] - expected).abs() < 1e-4,
            "{:?}",
            half.texels[0]
        );
        assert!((half.texels[0][1] - expected).abs() < 1e-4);
        assert_eq!(picture.mip(9).width, 1, "clamped to the last level");
    }

    #[test]
    fn tiled_preview_limits_size_and_draws_four_copies() {
        let (width, height, rgba) = present(
            &checker(),
            Look {
                channel: Channel::Rgb,
                exposure: 0.0,
                tiled: true,
            },
            64,
        );
        assert_eq!((width, height), (8, 4));
        assert_eq!(
            pixel(&rgba, width, 4, 0),
            pixel(&rgba, width, 0, 0),
            "the copy to the right starts again"
        );
        let big = Picture {
            width: 4096,
            height: 1024,
            hdr: false,
            texels: vec![[0.5; 4]; 4096 * 1024],
        };
        let (width, height, _) = present(
            &big,
            Look {
                channel: Channel::Rgb,
                exposure: 0.0,
                tiled: false,
            },
            1024,
        );
        assert_eq!((width, height), (1024, 256));
    }

    fn quad_mesh() -> EditableMesh {
        let mut mesh = EditableMesh {
            positions: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(2.0, 1.0, 0.0),
            ],
            ..EditableMesh::default()
        };
        let corner = |vertex: u32, u: f32, v: f32| Corner::new(vertex, Vec2::new(u, v));
        mesh.faces.push(Face::new(vec![
            corner(0, 0.0, 0.0),
            corner(1, 0.5, 0.0),
            corner(2, 0.5, 1.0),
            corner(3, 0.0, 1.0),
        ]));
        let mut right = Face::new(vec![
            corner(1, 0.5, 0.0),
            corner(4, 1.0, 0.0),
            corner(5, 1.0, 1.0),
            corner(2, 0.5, 1.0),
        ]);
        right.material = 1;
        mesh.faces.push(right);
        mesh
    }

    #[test]
    fn decode_reads_dds_plain_and_block_compressed() {
        use asterune_texture::Format;
        let rgba: Vec<u8> = (0..32)
            .flat_map(|index| {
                if index % 8 < 4 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            })
            .collect();
        let plain = asterune_texture::dds_with_mips(Format::Rgba8, 8, 4, &rgba).unwrap();
        let picture = decode(&plain).unwrap();
        assert_eq!((picture.width, picture.height), (8, 4));
        assert_eq!(picture.texel(1, 1), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(picture.texel(6, 2), [0.0, 0.0, 1.0, 1.0]);
        let blocks = asterune_texture::encode_level(Format::Bc1, 8, 4, &rgba).unwrap();
        let compressed = asterune_texture::write_dds(Format::Bc1, 8, 4, &[blocks]).unwrap();
        let picture = decode(&compressed).unwrap();
        let (red, blue) = (picture.texel(1, 1), picture.texel(6, 2));
        assert!(red[0] > 0.95 && red[2] < 0.05, "{red:?}");
        assert!(blue[2] > 0.95 && blue[0] < 0.05, "{blue:?}");
    }

    #[test]
    fn pixel_aligned_uv_edge_occupies_single_row() {
        let (width, height) = (448u32, 448u32);
        let mut raster = view::Raster::new(width, height);
        let a = [0.55 * width as f32, 0.75 * height as f32];
        let b = [0.85 * width as f32, 0.75 * height as f32];
        raster.line(a, b, LINE, false);
        let rows: std::collections::BTreeSet<u32> = (0..width * height)
            .filter(|at| raster.pixels[(*at * 4 + 3) as usize] > 0)
            .map(|at| at / width)
            .collect();
        assert_eq!(rows.len(), 1, "drawn in rows {rows:?}");
    }

    #[test]
    fn overlay_tile_follows_zoom_within_limit() {
        assert_eq!(overlay_tile((64, 32), None, 1), (64, 32));
        assert_eq!(overlay_tile((64, 32), Some(7.0), 1), (448, 224));
        assert_eq!(overlay_tile((1024, 512), Some(0.25), 1), (256, 128));
        assert_eq!(overlay_tile((1024, 1024), Some(4.0), 1), (2048, 2048));
        assert_eq!(overlay_tile((64, 64), Some(20.0), 2), (1024, 1024));
        assert_eq!(overlay_tile((64, 64), Some(f64::NAN), 1), (64, 64));
    }

    #[test]
    fn uv_overlay_outlines_faces_and_fills_selected() {
        let mesh = quad_mesh();
        let (width, height) = (40, 20);
        let layout = uv_overlay(
            &mesh,
            &UvLayout {
                faces: vec![1],
                ..UvLayout::default()
            },
            (width, height),
        );
        let at = |x: u32, y: u32| pixel(&layout, width, x, y);
        assert!(at(20, 10)[3] > 0, "the shared edge is drawn");
        assert_eq!(at(10, 10)[3], 0, "inside an unselected face is clear");
        assert_eq!(at(30, 10), FILL, "inside the selected face is filled");
        let only_left = uv_overlay(
            &mesh,
            &UvLayout {
                material: Some(0),
                faces: vec![1],
                ..UvLayout::default()
            },
            (width, height),
        );
        assert_eq!(
            pixel(&only_left, width, 30, 10)[3],
            0,
            "the other material is left out"
        );
    }

    #[test]
    fn uv_overlay_marks_seams_and_picked_edges_and_vertices() {
        let mut mesh = quad_mesh();
        mesh.faces[0].corners[0].seam = true;
        let (width, height) = (40, 20);
        let layout = UvLayout {
            edges: vec![asterune_geometry::EdgeKey::new(1, 2)],
            vertices: vec![3],
            ..UvLayout::default()
        };
        let drawn = uv_overlay(&mesh, &layout, (width, height));
        let at = |x: u32, y: u32| pixel(&drawn, width, x, y);
        assert_eq!(at(10, 0), SEAM, "the seam is red");
        assert_eq!(at(30, 0)[..3], LINE[..3], "a plain edge is not");
        assert_eq!(at(20, 10), PICKED, "the picked edge (u = 0.5) is marked");
        assert_eq!(at(1, 18), PICKED, "the picked vertex at (0, 1) is marked");
        let lightmap = {
            let mut mesh = mesh.clone();
            mesh.copy_uvs(
                asterune_geometry::UvChannel::Texture,
                asterune_geometry::UvChannel::Lightmap,
            );
            for corner in mesh.faces.iter_mut().flat_map(|face| &mut face.corners) {
                corner.uv2 = corner.uv2.map(|uv| uv * 0.5);
            }
            uv_overlay(
                &mesh,
                &UvLayout {
                    channel: asterune_geometry::UvChannel::Lightmap,
                    ..UvLayout::default()
                },
                (width, height),
            )
        };
        assert_eq!(
            pixel(&lightmap, width, 30, 15)[3],
            0,
            "the lightmap layout fills only its quarter"
        );
        assert!(pixel(&lightmap, width, 10, 5)[3] > 0);
    }

    #[test]
    fn hdr_files_decode_linear() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::Rgb32FImage::from_pixel(2, 2, image::Rgb([4.0, 0.5, 0.25]))
            .write_to(&mut bytes, image::ImageFormat::Hdr)
            .unwrap();
        let picture = decode(bytes.get_ref()).unwrap();
        assert!(picture.hdr);
        assert!(
            (picture.texels[0][0] - 4.0).abs() < 0.05,
            "{:?}",
            picture.texels[0]
        );
    }
}
