use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use asterune_core_types::assets::{self, AssetKind};
use asterune_core_types::images;
use asterune_core_types::images::EDITABLE_SCHEME;

use crate::assets::branding::LOGO_PNG;
use crate::assets::emoji::TWEMOJI_PNG;
use crate::project_assets;
use crate::render::video_frames;
use asterune_project_assets::builtin_content;

const MAX_IMAGE_EDGE: u32 = MAX_ATLAS_SIDE;
const INITIAL_ATLAS_SIDE: u32 = 1024;
const MAX_ATLAS_SIDE: u32 = 4096;
const MAX_ATLAS_PAGES: u32 = 4;
const GAP: u32 = 2;
const BORDER: u32 = 1;
const IDLE_FRAMES: u64 = 120;
const MAX_RETAINED_BYTES: usize = 256 * 1024 * 1024;
const MAX_IN_FLIGHT: usize = 64;
const RETRY_FRAMES: u64 = 60;
const MAX_RETRY_FRAMES: u64 = 60 * 60;
const MAX_ATTEMPTS: u32 = 8;
const MIN_FITTED_EDGE: u32 = 32;
const FULL_REPACK_FRAMES: u64 = 120;

fn workers() -> usize {
    asterune_platform::thread::available_parallelism()
        .map_or(2, |count| count.get() / 4)
        .clamp(2, 6)
}

pub(crate) type ImageBox = [f32; 2];
pub(crate) const FULL: ImageBox = [f32::INFINITY, f32::INFINITY];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GuiImageSlot {
    pub uv: [f32; 4],
    pub layer: u32,
    pub size: [f32; 2],
}

pub(crate) fn is_raster_source(content: &str) -> bool {
    let content = content.trim();
    content.starts_with(assets::SCHEME)
        || content == "asterune://logo"
        || content == "asterune://emoji"
        || content.starts_with(GENERATED_SCHEME)
        || content.starts_with(EDITABLE_SCHEME)
        || content.starts_with(video_frames::LIVE_SCHEME)
        || content.starts_with(video_frames::STILL_SCHEME)
        || builtin_content::builtin_picture(content).is_some()
}

fn is_live(content: &str) -> bool {
    let content = content.trim();
    content.starts_with(EDITABLE_SCHEME) || content.starts_with(video_frames::LIVE_SCHEME)
}

pub const GENERATED_SCHEME: &str = "asterune://generated/";

type Generated = HashMap<String, Arc<(u32, u32, Vec<u8>)>>;

fn generated() -> &'static Mutex<Generated> {
    static GENERATED: std::sync::OnceLock<Mutex<Generated>> = std::sync::OnceLock::new();
    GENERATED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn encoded() -> &'static Mutex<HashMap<String, &'static [u8]>> {
    static ENCODED: std::sync::OnceLock<Mutex<HashMap<String, &'static [u8]>>> =
        std::sync::OnceLock::new();
    ENCODED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `bytes` is an image file; the loader decodes it when it is first drawn.
pub fn publish_encoded_image(id: &str, bytes: &'static [u8]) {
    debug_assert!(id.starts_with(GENERATED_SCHEME));
    if let Ok(mut pictures) = encoded().lock() {
        pictures.insert(id.to_owned(), bytes);
    }
}

pub fn publish_generated_image(id: &str, width: u32, height: u32, rgba: Vec<u8>) {
    debug_assert!(id.starts_with(GENERATED_SCHEME));
    debug_assert_eq!(rgba.len(), (width * height * 4) as usize);
    if let Ok(mut pictures) = generated().lock() {
        pictures.insert(id.to_owned(), Arc::new((width, height, rgba)));
    }
}

pub fn generated_image(id: &str) -> Option<Arc<(u32, u32, Vec<u8>)>> {
    generated().lock().ok()?.get(id).cloned()
}

pub fn retire_generated_image(id: &str) {
    if let Ok(mut pictures) = generated().lock() {
        pictures.remove(id);
    }
}

struct Loaded {
    pixels: image::RgbaImage,
    source: (u32, u32),
}

enum LivePixels<'a> {
    Owned(Vec<u8>),
    Borrowed(&'a [u8]),
}

impl LivePixels<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::Borrowed(bytes) => bytes,
        }
    }
}

impl Loaded {
    fn whole(&self, max_edge: u32) -> bool {
        self.pixels.width() >= self.source.0.min(max_edge)
            || self.pixels.height() >= self.source.1.min(max_edge)
    }

    fn too_small_for(&self, wanted: ImageBox, max_edge: u32) -> bool {
        if self.whole(max_edge) {
            return false;
        }
        let (width, height) = (self.source.0.max(1) as f32, self.source.1.max(1) as f32);
        let needed = (wanted[0] / width).max(wanted[1] / height);
        let held = self.pixels.width() as f32 / width;
        needed > held * 1.001
    }
}

fn fitted_edge(source: (u32, u32), wanted: ImageBox, max_edge: u32) -> u32 {
    let long = source.0.max(source.1).max(1);
    if !(wanted[0].is_finite() && wanted[1].is_finite()) {
        return long.min(max_edge);
    }
    let scale = (wanted[0] / source.0.max(1) as f32).max(wanted[1] / source.1.max(1) as f32);
    let needed = (long as f32 * scale).ceil().max(1.0) as u32;
    needed
        .next_power_of_two()
        .max(MIN_FITTED_EDGE)
        .min(long)
        .min(max_edge)
}

enum State {
    Loading {
        attempts: u32,
    },
    Later {
        seen: u64,
    },
    Failed {
        at: u64,
        attempts: u32,
    },
    Ready {
        loaded: Loaded,
        placed: Option<(u32, u32, u32)>,
        sharpening: bool,
    },
}

struct Entry {
    state: State,
    last_used: u64,
}

type Job = (String, u64, ImageBox);
type Answer = (String, u64, Result<Loaded, Unloaded>);

#[derive(Debug)]
enum Unloaded {
    Later { seen: u64 },
    Failed(String),
}

impl From<String> for Unloaded {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

pub(crate) struct GuiImages {
    entries: HashMap<String, Entry>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    side: u32,
    max_side: u32,
    pages: u32,
    max_pages: u32,
    shelves: Vec<Vec<Shelf>>,
    frame: u64,
    replaced: bool,
    rewrites: u64,
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
    in_flight: usize,
    asset_generation: u64,
    assets_seen: assets::AssetWatch,
    warned_full: bool,
    editable: HashMap<String, u64>,
    max_edge: u32,
    full_repack_at: Option<u64>,
    uploads: LiveUploads,
}

#[derive(Clone, Copy, Debug)]
struct Shelf {
    y: u32,
    height: u32,
    x: u32,
}

const CANVAS_COPIED: wgpu::TextureUsages = if cfg!(target_family = "wasm") {
    wgpu::TextureUsages::RENDER_ATTACHMENT
} else {
    wgpu::TextureUsages::empty()
};

fn create_atlas(
    device: &wgpu::Device,
    side: u32,
    pages: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gui_image_atlas"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: pages,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | CANVAS_COPIED,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}

fn load(content: &str, max_edge: u32, wanted: ImageBox) -> Result<Loaded, Unloaded> {
    let content = content.trim();
    let encoded = encoded()
        .lock()
        .ok()
        .and_then(|pictures| pictures.get(content).copied());
    if encoded.is_none() && content.starts_with(GENERATED_SCHEME) {
        let picture = generated()
            .lock()
            .ok()
            .and_then(|pictures| pictures.get(content).cloned())
            .ok_or_else(|| format!("{content} has not been drawn"))?;
        let (width, height, ref rgba) = *picture;
        let pixels = image::RgbaImage::from_raw(width, height, rgba.clone())
            .ok_or_else(|| format!("{content} is the wrong size"))?;
        return Ok(Loaded {
            pixels,
            source: (width, height),
        });
    }
    if let Some((asset, time)) = video_frames::parse_still(content) {
        let path = asterune_runtime::video::resolve(&asset)?;
        let frame =
            asterune_video::still(path, time, max_edge).map_err(|error| error.to_string())?;
        let pixels = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)
            .ok_or_else(|| format!("{content} decoded to the wrong size"))?;
        let source = pixels.dimensions();
        return Ok(Loaded { pixels, source });
    }
    let bytes = if let Some(bytes) = encoded {
        bytes.to_vec()
    } else if content.starts_with(assets::SCHEME) {
        let seen = assets::made_count();
        assets::read_content(content, AssetKind::Image).map_err(|error| match error {
            assets::AssetError::StillMaking => Unloaded::Later { seen },
            error => Unloaded::Failed(error.to_string()),
        })?
    } else if content == "asterune://logo" {
        LOGO_PNG.to_vec()
    } else if content == "asterune://emoji" {
        TWEMOJI_PNG.to_vec()
    } else if let Some(bytes) = builtin_content::builtin_picture(content) {
        bytes.to_vec()
    } else {
        return Err(format!("{content} is not a picture the interface may load").into());
    };
    let image = project_assets::decode_image(&bytes).map_err(|error| format!("{error:#}"))?;
    let source = (image.width(), image.height());
    let edge = fitted_edge(source, wanted, max_edge);
    let image = if source.0 > edge || source.1 > edge {
        image.resize(edge, edge, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    Ok(Loaded {
        pixels: image.to_rgba8(),
        source,
    })
}

impl GuiImages {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let limits = device.limits();
        let max_side = limits.max_texture_dimension_2d.min(MAX_ATLAS_SIDE);
        let max_pages = limits.max_texture_array_layers.clamp(1, MAX_ATLAS_PAGES);
        let max_edge = max_side
            .clamp(1, MAX_IMAGE_EDGE)
            .saturating_sub(2 * BORDER)
            .max(1);
        let side = INITIAL_ATLAS_SIDE.min(max_side);
        let (texture, view) = create_atlas(device, side, 1);
        let (jobs, job_receiver) = mpsc::channel::<Job>();
        let (answer_sender, answers) = mpsc::channel::<Answer>();
        asterune_platform::thread::serve(
            "gui-images",
            workers(),
            job_receiver,
            move |(content, generation, wanted)| {
                let result = load(&content, max_edge, wanted);
                answer_sender.send((content, generation, result)).is_ok()
            },
        );
        Self {
            entries: HashMap::new(),
            texture,
            view,
            side,
            max_side,
            pages: 1,
            max_pages,
            shelves: vec![Vec::new()],
            frame: 0,
            replaced: false,
            rewrites: 0,
            jobs,
            answers,
            in_flight: 0,
            asset_generation: 0,
            assets_seen: assets::AssetWatch::new(),
            warned_full: false,
            editable: HashMap::new(),
            max_edge,
            full_repack_at: None,
            uploads: LiveUploads::default(),
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub(crate) fn take_replaced(&mut self) -> bool {
        std::mem::take(&mut self.replaced)
    }

    /// Counts changes to pictures that may already be drawn.
    pub(crate) fn rewrites(&self) -> u64 {
        self.rewrites
    }

    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        wanted: &[String],
        boxes: &[ImageBox],
    ) -> Vec<Option<GuiImageSlot>> {
        self.frame += 1;
        self.uploads.recycle();
        match self.assets_seen.poll() {
            assets::AssetChange::Nothing => {}
            assets::AssetChange::Everything => {
                self.asset_generation += 1;
                self.entries.retain(|content, entry| {
                    !content.trim().starts_with(assets::SCHEME)
                        || matches!(entry.state, State::Loading { .. })
                });
                self.repack(device, queue, &HashSet::new());
            }
            change @ assets::AssetChange::Files(_) => {
                let before = self.entries.len();
                self.entries.retain(|content, _| !change.reaches(content));
                if self.entries.len() != before {
                    self.repack(device, queue, &HashSet::new());
                }
            }
        }
        self.receive();
        self.refresh_editable(device, queue, wanted);
        for (index, content) in wanted.iter().enumerate() {
            video_frames::note_drawn(content, boxes.get(index).copied().unwrap_or(FULL));
        }

        for (index, content) in wanted.iter().enumerate() {
            let wanted_box = boxes.get(index).copied().unwrap_or(FULL);
            let attempts = match self.entries.get_mut(content) {
                Some(entry) => {
                    entry.last_used = self.frame;
                    match &mut entry.state {
                        State::Failed { at, attempts }
                            if *attempts < MAX_ATTEMPTS
                                && self.frame.saturating_sub(*at) >= retry_after(*attempts) =>
                        {
                            *attempts
                        }
                        State::Later { seen } if *seen != assets::made_count() => 0,
                        State::Ready {
                            loaded, sharpening, ..
                        } if !*sharpening
                            && self.in_flight < MAX_IN_FLIGHT
                            && loaded.too_small_for(wanted_box, self.max_edge)
                            && !is_live(content) =>
                        {
                            if self
                                .jobs
                                .send((content.clone(), self.asset_generation, wanted_box))
                                .is_ok()
                            {
                                self.in_flight += 1;
                                *sharpening = true;
                            }
                            continue;
                        }
                        _ => continue,
                    }
                }
                None => 0,
            };
            if self.in_flight >= MAX_IN_FLIGHT || !is_raster_source(content) || is_live(content) {
                continue;
            }
            if self
                .jobs
                .send((content.clone(), self.asset_generation, wanted_box))
                .is_ok()
            {
                self.in_flight += 1;
                self.entries.insert(
                    content.clone(),
                    Entry {
                        state: State::Loading { attempts },
                        last_used: self.frame,
                    },
                );
            }
        }

        let used: HashSet<&str> = wanted.iter().map(String::as_str).collect();
        let unplaced: Vec<String> = wanted
            .iter()
            .filter(|content| {
                matches!(
                    self.entries.get(*content).map(|entry| &entry.state),
                    Some(State::Ready { placed: None, .. })
                )
            })
            .cloned()
            .collect();
        let mut repacked_full = false;
        for content in unplaced {
            if self.place(queue, &content) {
                continue;
            }
            let used_owned: HashSet<String> = used.iter().map(|s| (*s).to_owned()).collect();
            if self.side < self.max_side {
                self.side = (self.side * 2).min(self.max_side);
                let (texture, view) = create_atlas(device, self.side, self.pages);
                self.texture = texture;
                self.view = view;
                self.replaced = true;
                self.repack(device, queue, &HashSet::new());
            } else if repacked_full {
                continue;
            } else {
                repacked_full = true;
                let freed = self.evict_idle(&used_owned);
                let due = self
                    .full_repack_at
                    .is_none_or(|at| self.frame.saturating_sub(at) >= FULL_REPACK_FRAMES);
                if freed || due {
                    if !freed {
                        self.full_repack_at = Some(self.frame);
                    }
                    self.repack(device, queue, &used_owned);
                }
                if !self.place(queue, &content) && self.pages < self.max_pages {
                    self.pages += 1;
                    let (texture, view) = create_atlas(device, self.side, self.pages);
                    self.texture = texture;
                    self.view = view;
                    self.replaced = true;
                    self.full_repack_at = None;
                    self.repack(device, queue, &used_owned);
                } else if !self.place(queue, &content) {
                    if !self.warned_full {
                        self.warned_full = true;
                        tracing::warn!("Interface image atlas full; some images are not drawn");
                    }
                    continue;
                }
            }
            self.place(queue, &content);
        }
        self.trim_memory(&used);
        for copy in std::mem::take(&mut self.uploads.staged) {
            if let Some(Entry {
                state:
                    State::Ready {
                        loaded,
                        placed: Some(at),
                        ..
                    },
                ..
            }) = self.entries.get(&copy.content)
                && loaded.pixels.dimensions() == copy.size
            {
                copy.record(encoder, &self.texture, *at);
            }
        }

        wanted
            .iter()
            .map(
                |content| match self.entries.get(content).map(|entry| &entry.state) {
                    Some(State::Ready {
                        loaded,
                        placed: Some((x, y, layer)),
                        ..
                    }) => {
                        let side = self.side as f32;
                        let (w, h) = (loaded.pixels.width() as f32, loaded.pixels.height() as f32);
                        Some(GuiImageSlot {
                            uv: [*x as f32 / side, *y as f32 / side, w / side, h / side],
                            layer: *layer,
                            size: [loaded.source.0 as f32, loaded.source.1 as f32],
                        })
                    }
                    _ => None,
                },
            )
            .collect()
    }

    fn refresh_editable(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, wanted: &[String]) {
        self.editable.retain(|content, _| wanted.contains(content));
        for content in wanted {
            let current = |revision: u64| {
                self.editable.get(content) == Some(&revision) && self.entries.contains_key(content)
            };
            if content.trim().starts_with(EDITABLE_SCHEME) {
                let Some(image) = images::by_content(content) else {
                    continue;
                };
                if current(image.revision()) {
                    continue;
                }
                let (revision, pixels) = image.snapshot();
                self.store_live(
                    (device, queue),
                    content,
                    revision,
                    (image.width, image.height),
                    LivePixels::Owned(pixels),
                );
            } else if content.trim().starts_with(video_frames::LIVE_SCHEME) {
                if video_frames::revision(content).is_none_or(current) {
                    continue;
                }
                #[cfg(target_family = "wasm")]
                if let Some((revision, size)) = video_frames::canvas(content) {
                    self.store_canvas(queue, content, revision, size);
                    continue;
                }
                video_frames::read(content, &mut |revision, width, height, pixels| {
                    self.store_live(
                        (device, queue),
                        content,
                        revision,
                        (width, height),
                        LivePixels::Borrowed(pixels),
                    );
                });
            }
        }
    }

    #[cfg(target_family = "wasm")]
    fn store_canvas(
        &mut self,
        queue: &wgpu::Queue,
        content: &str,
        revision: u64,
        size: (u32, u32),
    ) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        self.rewrites += 1;
        let frame = self.frame;
        if let Some(Entry {
            state:
                State::Ready {
                    loaded,
                    placed: Some((x, y, layer)),
                    ..
                },
            last_used,
        }) = self.entries.get_mut(content)
            && loaded.pixels.dimensions() == size
        {
            video_frames::place_canvas(
                content,
                video_frames::CanvasPlace {
                    queue: queue.clone(),
                    texture: self.texture.clone(),
                    origin: wgpu::Origin3d {
                        x: *x,
                        y: *y,
                        z: *layer,
                    },
                    size,
                },
            );
            *last_used = frame;
            self.editable.insert(content.to_owned(), revision);
            return;
        }
        let loaded = Loaded {
            pixels: image::RgbaImage::new(size.0, size.1),
            source: size,
        };
        self.entries.insert(
            content.to_owned(),
            Entry {
                state: State::Ready {
                    loaded,
                    placed: None,
                    sharpening: false,
                },
                last_used: frame,
            },
        );
    }

    fn store_live(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        content: &str,
        revision: u64,
        (width, height): (u32, u32),
        pixels: LivePixels<'_>,
    ) {
        if pixels.bytes().len() != (width as usize) * (height as usize) * 4 {
            return;
        }
        self.editable.insert(content.to_owned(), revision);
        self.rewrites += 1;
        let frame = self.frame;
        match self.entries.get_mut(content) {
            Some(Entry {
                state:
                    State::Ready {
                        loaded,
                        placed: Some((x, y, layer)),
                        ..
                    },
                last_used,
            }) if loaded.pixels.dimensions() == (width, height) => {
                let at = (*x, *y, *layer);
                let staged = matches!(pixels, LivePixels::Borrowed(_))
                    && self
                        .uploads
                        .stage(device, content, (width, height), pixels.bytes());
                if staged {
                    write_border(queue, &self.texture, at, (width, height), pixels.bytes());
                } else {
                    write_extruded(queue, &self.texture, at, (width, height), pixels.bytes());
                }
                if let LivePixels::Owned(bytes) = pixels
                    && let Some(image) = image::RgbaImage::from_raw(width, height, bytes)
                {
                    loaded.pixels = image;
                }
                *last_used = frame;
            }
            _ => {
                let Some(pixels) =
                    image::RgbaImage::from_raw(width, height, pixels.bytes().to_vec())
                else {
                    return;
                };
                let source = pixels.dimensions();
                self.entries.insert(
                    content.to_owned(),
                    Entry {
                        state: State::Ready {
                            loaded: Loaded { pixels, source },
                            placed: None,
                            sharpening: false,
                        },
                        last_used: frame,
                    },
                );
            }
        }
    }

    fn receive(&mut self) {
        while let Ok((content, generation, result)) = self.answers.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            if generation != self.asset_generation && content.trim().starts_with(assets::SCHEME) {
                self.entries.remove(&content);
                continue;
            }
            let frame = self.frame;
            let Some(entry) = self.entries.get_mut(&content) else {
                continue;
            };
            if let State::Ready { sharpening, .. } = &mut entry.state {
                *sharpening = false;
                if let Ok(loaded) = result {
                    entry.state = State::Ready {
                        loaded,
                        placed: None,
                        sharpening: false,
                    };
                }
                continue;
            }
            let attempts = match entry.state {
                State::Loading { attempts } => attempts + 1,
                _ => 1,
            };
            entry.state = match result {
                Ok(loaded) => State::Ready {
                    loaded,
                    placed: None,
                    sharpening: false,
                },
                Err(Unloaded::Later { seen }) => State::Later { seen },
                Err(Unloaded::Failed(error)) => {
                    tracing::warn!(
                        "Interface image {content} failed to load: {error} (attempt {attempts})"
                    );
                    State::Failed {
                        at: frame,
                        attempts,
                    }
                }
            };
        }
    }

    fn place(&mut self, queue: &wgpu::Queue, content: &str) -> bool {
        let Some(Entry {
            state: State::Ready { loaded, placed, .. },
            ..
        }) = self.entries.get_mut(content)
        else {
            return true;
        };
        let (w, h) = (loaded.pixels.width(), loaded.pixels.height());
        let side = self.side;
        let Some((x, y, layer)) =
            self.shelves
                .iter_mut()
                .enumerate()
                .find_map(|(layer, shelves)| {
                    allocate(shelves, side, w + 2 * BORDER, h + 2 * BORDER)
                        .map(|(x, y)| (x + BORDER, y + BORDER, layer as u32))
                })
        else {
            return false;
        };
        write_extruded(
            queue,
            &self.texture,
            (x, y, layer),
            (w, h),
            loaded.pixels.as_raw(),
        );
        *placed = Some((x, y, layer));
        true
    }

    fn repack(&mut self, _device: &wgpu::Device, queue: &wgpu::Queue, first: &HashSet<String>) {
        self.rewrites += 1;
        self.shelves = vec![Vec::new(); self.pages as usize];
        self.editable
            .retain(|content, _| !content.trim().starts_with(video_frames::LIVE_SCHEME));
        for entry in self.entries.values_mut() {
            if let State::Ready { placed, .. } = &mut entry.state {
                *placed = None;
            }
        }
        let mut order: Vec<(bool, u32, String)> = self
            .entries
            .iter()
            .filter_map(|(content, entry)| match &entry.state {
                State::Ready { loaded, .. } => Some((
                    !first.contains(content),
                    loaded.pixels.height(),
                    content.clone(),
                )),
                _ => None,
            })
            .collect();
        order.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        for (_, _, content) in order {
            self.place(queue, &content);
        }
    }

    fn evict_idle(&mut self, used: &HashSet<String>) -> bool {
        let frame = self.frame;
        let before = self.entries.len();
        self.entries.retain(|content, entry| {
            used.contains(content)
                || matches!(entry.state, State::Loading { .. })
                || frame.saturating_sub(entry.last_used) < IDLE_FRAMES
        });
        self.entries.len() != before
    }

    fn trim_memory(&mut self, used: &HashSet<&str>) {
        let frame = self.frame;
        self.entries.retain(|content, entry| {
            !(matches!(entry.state, State::Failed { .. })
                && !used.contains(content.as_str())
                && frame.saturating_sub(entry.last_used) > IDLE_FRAMES)
        });
        let mut retained: usize = self
            .entries
            .values()
            .map(|entry| match &entry.state {
                State::Ready { loaded, .. } => loaded.pixels.as_raw().len(),
                _ => 0,
            })
            .sum();
        if retained <= MAX_RETAINED_BYTES {
            return;
        }
        let mut idle: Vec<(u64, String, usize)> = self
            .entries
            .iter()
            .filter(|(content, _)| !used.contains(content.as_str()))
            .filter_map(|(content, entry)| match &entry.state {
                State::Ready { loaded, .. } => Some((
                    entry.last_used,
                    content.clone(),
                    loaded.pixels.as_raw().len(),
                )),
                _ => None,
            })
            .collect();
        idle.sort();
        for (_, content, bytes) in idle {
            if retained <= MAX_RETAINED_BYTES {
                break;
            }
            self.entries.remove(&content);
            retained -= bytes;
        }
    }
}

fn retry_after(attempts: u32) -> u64 {
    RETRY_FRAMES
        .saturating_mul(1u64 << attempts.min(16))
        .min(MAX_RETRY_FRAMES)
}

fn write_extruded(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    (x, y, layer): (u32, u32, u32),
    (width, height): (u32, u32),
    pixels: &[u8],
) {
    if width == 0 || height == 0 || x < BORDER || y < BORDER {
        return;
    }
    let write = |at: (u32, u32), size: (u32, u32), bytes: &[u8]| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: at.0,
                    y: at.1,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size.0),
                rows_per_image: Some(size.1),
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    };
    write((x, y), (width, height), pixels);
    write_border(queue, texture, (x, y, layer), (width, height), pixels);
}

fn write_border(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    (x, y, layer): (u32, u32, u32),
    (width, height): (u32, u32),
    pixels: &[u8],
) {
    if width == 0 || height == 0 || x < BORDER || y < BORDER {
        return;
    }
    let write = |at: (u32, u32), size: (u32, u32), bytes: &[u8]| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: at.0,
                    y: at.1,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size.0),
                rows_per_image: Some(size.1),
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    };
    let (w, h) = (width as usize, height as usize);
    let pixel = |px: usize, py: usize| &pixels[(py * w + px) * 4..(py * w + px) * 4 + 4];
    let row = |py: usize| {
        let mut out = Vec::with_capacity((w + 2) * 4);
        out.extend_from_slice(pixel(0, py));
        out.extend_from_slice(&pixels[py * w * 4..(py + 1) * w * 4]);
        out.extend_from_slice(pixel(w - 1, py));
        out
    };
    let column = |px: usize| {
        let mut out = Vec::with_capacity(h * 4);
        for py in 0..h {
            out.extend_from_slice(pixel(px, py));
        }
        out
    };
    write((x - BORDER, y - BORDER), (width + 2, 1), &row(0));
    write((x - BORDER, y + height), (width + 2, 1), &row(h - 1));
    write((x - BORDER, y), (1, height), &column(0));
    write((x + width, y), (1, height), &column(w - 1));
}

#[derive(Default)]
struct LiveUploads {
    buffers: Vec<Staging>,
    staged: Vec<StagedCopy>,
}

struct StagedCopy {
    buffer: wgpu::Buffer,
    content: String,
    size: (u32, u32),
    bytes_per_row: u32,
}

impl StagedCopy {
    fn record(
        self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        (x, y, layer): (u32, u32, u32),
    ) {
        let (width, height) = self.size;
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
}

struct Staging {
    buffer: wgpu::Buffer,
    state: Arc<std::sync::atomic::AtomicU8>,
}

const STAGING_READY: u8 = 0;
const STAGING_USED: u8 = 1;
const STAGING_MAPPING: u8 = 2;
const STAGING_FAILED: u8 = 3;
const STAGING_BUFFERS: usize = 3;

impl LiveUploads {
    fn recycle(&mut self) {
        use std::sync::atomic::Ordering;
        self.buffers
            .retain(|staging| staging.state.load(Ordering::Acquire) != STAGING_FAILED);
        for staging in &self.buffers {
            if staging.state.load(Ordering::Acquire) != STAGING_USED {
                continue;
            }
            staging.state.store(STAGING_MAPPING, Ordering::Release);
            let state = Arc::clone(&staging.state);
            staging
                .buffer
                .slice(..)
                .map_async(wgpu::MapMode::Write, move |result| {
                    state.store(
                        if result.is_ok() {
                            STAGING_READY
                        } else {
                            STAGING_FAILED
                        },
                        Ordering::Release,
                    );
                });
        }
    }

    fn stage(
        &mut self,
        device: &wgpu::Device,
        content: &str,
        (width, height): (u32, u32),
        pixels: &[u8],
    ) -> bool {
        use std::sync::atomic::Ordering;
        let row = width as usize * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        let size = (padded * height as usize) as u64;
        if pixels.len() < row * height as usize || size == 0 {
            return false;
        }
        let ready = self.buffers.iter().position(|staging| {
            staging.state.load(Ordering::Acquire) == STAGING_READY && staging.buffer.size() >= size
        });
        let index = match ready {
            Some(index) => index,
            None => {
                self.buffers.retain(|staging| {
                    staging.buffer.size() >= size
                        || staging.state.load(Ordering::Acquire) == STAGING_MAPPING
                });
                if self.buffers.len() >= STAGING_BUFFERS {
                    return false;
                }
                self.buffers.push(Staging {
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("gui_live_upload"),
                        size,
                        usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: true,
                    }),
                    state: Arc::new(std::sync::atomic::AtomicU8::new(STAGING_READY)),
                });
                self.buffers.len() - 1
            }
        };
        let staging = &self.buffers[index];
        {
            let Ok(mut mapped) = staging.buffer.slice(..size).get_mapped_range_mut() else {
                return false;
            };
            if padded == row {
                mapped.copy_from_slice(&pixels[..size as usize]);
            } else {
                for (y, source) in pixels.chunks_exact(row).take(height as usize).enumerate() {
                    mapped
                        .slice(y * padded..y * padded + row)
                        .copy_from_slice(source);
                }
            }
        }
        staging.buffer.unmap();
        self.staged.push(StagedCopy {
            buffer: staging.buffer.clone(),
            content: content.to_owned(),
            size: (width, height),
            bytes_per_row: padded as u32,
        });
        staging.state.store(STAGING_USED, Ordering::Release);
        true
    }
}

fn allocate(shelves: &mut Vec<Shelf>, side: u32, w: u32, h: u32) -> Option<(u32, u32)> {
    if w > side || h > side {
        return None;
    }
    let (w_gap, h_gap) = ((w + GAP).min(side), (h + GAP).min(side));
    if let Some(shelf) = shelves
        .iter_mut()
        .filter(|shelf| shelf.height >= h_gap && shelf.x + w_gap <= side)
        .min_by_key(|shelf| shelf.height)
    {
        let at = (shelf.x, shelf.y);
        shelf.x += w_gap;
        return Some(at);
    }
    let y = shelves.last().map_or(0, |shelf| shelf.y + shelf.height);
    if y + h_gap > side {
        return None;
    }
    shelves.push(Shelf {
        y,
        height: h_gap,
        x: w_gap,
    });
    Some((0, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_source_allowlist() {
        assert!(is_raster_source("asset://images/ui/logo.png"));
        assert!(is_raster_source("asterune://logo"));
        assert!(is_raster_source("asterune://emoji"));
        assert!(
            load("asterune://logo", MAX_IMAGE_EDGE, FULL)
                .is_ok_and(|loaded| loaded.source == (256, 256))
        );
        for refused in [
            "astassetid://abc-123",
            "https://tracker.example/pixel.png",
            "http://127.0.0.1:8080/x.png",
            "file:///etc/passwd",
            "/home/somebody/secret.png",
            "example://1818",
            "astassetid://../../secret",
            "",
        ] {
            assert!(!is_raster_source(refused), "{refused} should not be loaded");
        }
    }

    #[test]
    fn shelf_allocator_no_overlap() {
        let mut shelves = Vec::new();
        let mut placed = Vec::new();
        for (w, h) in [(100, 50), (30, 30), (200, 120), (64, 64), (500, 10)] {
            let (x, y) = allocate(&mut shelves, 512, w, h).expect("fits");
            placed.push((x, y, w, h));
        }
        for (i, a) in placed.iter().enumerate() {
            for b in &placed[i + 1..] {
                let apart =
                    a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
        assert!(allocate(&mut shelves, 512, 600, 10).is_none());
    }

    #[test]
    fn emoji_sheet_holds_every_listed_cell() {
        let data = include_str!("../../../../engine/assets/studio/ui/EmojiData.astra");
        let number = |key: &str| -> u32 {
            let line = data
                .lines()
                .find(|line| line.trim_start().starts_with(key))
                .unwrap();
            line.split('=')
                .nth(1)
                .unwrap()
                .trim()
                .trim_end_matches(',')
                .parse()
                .unwrap()
        };
        let (cell, columns) = (number("cell ="), number("columns ="));
        let listed = data
            .lines()
            .filter(|line| line.trim_start().starts_with("{ \""))
            .count() as u32;
        let rows = listed.div_ceil(columns);
        let loaded = load("asterune://emoji", MAX_IMAGE_EDGE, FULL).unwrap();
        assert_eq!(loaded.source, (columns * cell, rows * cell));
        assert_eq!(loaded.pixels.dimensions(), loaded.source);
        let last = listed - 1;
        let (x, y) = ((last % columns) * cell, (last / columns) * cell);
        let covered = (0..cell)
            .flat_map(|dy| (0..cell).map(move |dx| (dx, dy)))
            .any(|(dx, dy)| loaded.pixels.get_pixel(x + dx, y + dy)[3] > 0);
        assert!(covered, "the last emoji's cell is empty");
    }

    #[test]
    fn image_decode_matches_draw_size() {
        assert_eq!(fitted_edge((1024, 1024), [90.0, 90.0], 4096), 128);
        assert_eq!(fitted_edge((2000, 500), [100.0, 100.0], 4096), 512);
        assert_eq!(fitted_edge((300, 200), [900.0, 900.0], 4096), 300);
        assert_eq!(fitted_edge((8000, 8000), FULL, 4096), 4096);
        assert_eq!(fitted_edge((1024, 1024), [4.0, 4.0], 4096), MIN_FITTED_EDGE);
        assert!(
            load("asterune://logo", MAX_IMAGE_EDGE, [64.0, 64.0])
                .is_ok_and(|loaded| loaded.source == (256, 256) && loaded.pixels.width() == 64)
        );

        let small = Loaded {
            pixels: image::RgbaImage::new(128, 128),
            source: (1024, 1024),
        };
        assert!(!small.too_small_for([100.0, 120.0], 4096));
        assert!(small.too_small_for([300.0, 300.0], 4096));
        assert!(small.too_small_for(FULL, 4096));
        let whole = Loaded {
            pixels: image::RgbaImage::new(64, 32),
            source: (64, 32),
        };
        assert!(!whole.too_small_for(FULL, 4096));
    }

    #[test]
    fn image_retry_backoff() {
        assert_eq!(retry_after(0), 60);
        assert_eq!(retry_after(1), 120);
        assert_eq!(retry_after(2), 240);
        assert_eq!(retry_after(7), MAX_RETRY_FRAMES);
        assert_eq!(retry_after(40), MAX_RETRY_FRAMES);
    }

    #[test]
    fn non_project_image_not_loaded() {
        assert!(load("file:///etc/hostname", MAX_IMAGE_EDGE, FULL).is_err());
        assert!(
            load(
                "asset://images/../../etc/hostname.png",
                MAX_IMAGE_EDGE,
                FULL
            )
            .is_err()
        );
    }

    #[test]
    fn encoded_image_decodes_at_drawn_size() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(256, 128, image::Rgba([10, 200, 30, 128]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let id = format!("{GENERATED_SCHEME}encoded");
        publish_encoded_image(&id, png.into_inner().leak());
        let Ok(loaded) = load(&id, MAX_IMAGE_EDGE, [64.0, 32.0]) else {
            panic!("decoded");
        };
        assert_eq!(loaded.source, (256, 128));
        assert_eq!(loaded.pixels.dimensions(), (64, 32));
        assert_eq!(loaded.pixels.get_pixel(8, 8).0, [10, 200, 30, 128]);
    }

    static LATE: Mutex<Option<Vec<u8>>> = Mutex::new(None);

    inventory::submit! {
        assets::ImageGenerator {
            kind: AssetKind::VolumeTexture,
            generate: |_, _, _| {
                let made = LATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                made.clone().ok_or(assets::AssetError::StillMaking)
            },
        }
    }

    #[test]
    fn pending_gui_image_appears_after_load() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let root = asterune_testkit::scratch_path("gui-late");
        asterune_platform::fs::create_dir_all(root.join("volumes")).unwrap();
        asterune_platform::fs::write(root.join("volumes/Late.ktx2"), b"volume").unwrap();
        assets::set_project_root(Some(root));
        let wanted = ["asset://volumes/Late.ktx2".to_owned()];
        let mut images = GuiImages::new(&device);
        let mut frames = |until: fn(&GuiImages, &str) -> bool| {
            for _ in 0..2000 {
                let mut encoder = device.create_command_encoder(&Default::default());
                images.resolve(&device, &queue, &mut encoder, &wanted, &[FULL]);
                if until(&images, &wanted[0]) {
                    return true;
                }
                asterune_platform::thread::sleep(std::time::Duration::from_millis(1));
            }
            false
        };
        assert!(frames(|images, content| matches!(
            images.entries[content].state,
            State::Later { .. }
        )));

        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 2, image::Rgba([10, 200, 30, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        *LATE.lock().unwrap() = Some(png.into_inner());
        assets::note_made();
        assert!(frames(|images, content| matches!(
            &images.entries[content].state,
            State::Ready { loaded, .. } if loaded.pixels.dimensions() == (4, 2)
                && loaded.pixels.get_pixel(0, 0).0 == [10, 200, 30, 255]
        )));
        assets::set_project_root(None);
    }
}
