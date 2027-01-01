use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use asterune_video::Frame;

use crate::render::gui_images::ImageBox;

pub(crate) const LIVE_SCHEME: &str = "asterune://video/";
pub(crate) const STILL_SCHEME: &str = "asterune://video-still/";

pub trait LiveSource: Send + Sync {
    fn revision(&self) -> u64;
    fn read(&self, read: &mut dyn FnMut(u32, u32, &[u8]));
    #[cfg(target_family = "wasm")]
    fn canvas_size(&self) -> Option<(u32, u32)> {
        None
    }
}

#[derive(Clone)]
enum Picture {
    Frame(Arc<Frame>),
    Source(Arc<dyn LiveSource>),
}

struct Live {
    revision: u64,
    picture: Picture,
}

impl Live {
    fn revision(&self) -> u64 {
        match &self.picture {
            Picture::Frame(_) => self.revision,
            Picture::Source(source) => source.revision(),
        }
    }
}

#[derive(Default)]
struct Registry {
    live: HashMap<u64, Live>,
    drawn: HashMap<u64, ImageBox>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn live_content(instance: u64) -> String {
    format!("{LIVE_SCHEME}{instance}")
}

pub(crate) fn still_content(asset: &str, position: f64) -> String {
    let milliseconds = (position.max(0.0) * 1000.0).round() as u64;
    format!("{STILL_SCHEME}{milliseconds}/{}", asset.trim())
}

pub(crate) fn parse_still(content: &str) -> Option<(String, f64)> {
    let rest = content.trim().strip_prefix(STILL_SCHEME)?;
    let (milliseconds, asset) = rest.split_once('/')?;
    Some((
        asset.to_owned(),
        milliseconds.parse::<u64>().ok()? as f64 / 1000.0,
    ))
}

fn instance_of(content: &str) -> Option<u64> {
    content.trim().strip_prefix(LIVE_SCHEME)?.parse().ok()
}

pub fn publish(instance: u64, frame: Arc<Frame>) {
    let mut registry = registry();
    match registry.live.get_mut(&instance) {
        Some(Live {
            picture: Picture::Frame(shown),
            ..
        }) if Arc::ptr_eq(shown, &frame) => {}
        Some(live) => {
            live.picture = Picture::Frame(frame);
            live.revision += 1;
        }
        None => {
            registry.live.insert(
                instance,
                Live {
                    revision: 1,
                    picture: Picture::Frame(frame),
                },
            );
        }
    }
}

pub fn publish_source(instance: u64, source: Arc<dyn LiveSource>) {
    registry().live.insert(
        instance,
        Live {
            revision: 0,
            picture: Picture::Source(source),
        },
    );
}

pub fn retire(instance: u64) {
    let mut registry = registry();
    registry.live.remove(&instance);
    registry.drawn.remove(&instance);
    #[cfg(target_family = "wasm")]
    PLACES.with_borrow_mut(|places| places.remove(&instance));
}

pub(crate) fn is_live(instance: u64) -> bool {
    registry().live.contains_key(&instance)
}

pub fn current(content: &str) -> Option<(u64, Arc<Frame>)> {
    let (revision, picture) = picture(content)?;
    match picture {
        Picture::Frame(frame) => Some((revision, frame)),
        Picture::Source(source) => {
            let mut frame = None;
            source.read(&mut |width, height, pixels| {
                frame = Some(Arc::new(Frame {
                    pts: 0.0,
                    width,
                    height,
                    pixels: pixels.to_vec(),
                }));
            });
            frame.map(|frame| (revision, frame))
        }
    }
}

fn picture(content: &str) -> Option<(u64, Picture)> {
    let instance = instance_of(content)?;
    let registry = registry();
    let live = registry.live.get(&instance)?;
    Some((live.revision(), live.picture.clone()))
}

pub(crate) fn revision(content: &str) -> Option<u64> {
    let instance = instance_of(content)?;
    registry().live.get(&instance).map(Live::revision)
}

#[cfg(target_family = "wasm")]
pub(crate) fn canvas(content: &str) -> Option<(u64, (u32, u32))> {
    match picture(content)? {
        (revision, Picture::Source(source)) => Some((revision, source.canvas_size()?)),
        _ => None,
    }
}

#[cfg(target_family = "wasm")]
pub(crate) struct CanvasPlace {
    pub queue: wgpu::Queue,
    pub texture: wgpu::Texture,
    pub origin: wgpu::Origin3d,
    pub size: (u32, u32),
}

#[cfg(target_family = "wasm")]
thread_local! {
    static PLACES: std::cell::RefCell<HashMap<u64, CanvasPlace>> = Default::default();
}

#[cfg(target_family = "wasm")]
pub(crate) fn place_canvas(content: &str, place: CanvasPlace) {
    if let Some(instance) = instance_of(content) {
        PLACES.with_borrow_mut(|places| places.insert(instance, place));
    }
}

#[cfg(target_family = "wasm")]
pub fn copy_canvas(instance: u64, canvas: web_sys::HtmlCanvasElement) {
    PLACES.with_borrow(|places| {
        let Some(place) = places.get(&instance) else {
            return;
        };
        let (width, height) = place.size;
        if (canvas.width(), canvas.height()) != place.size {
            return;
        }
        place.queue.copy_external_image_to_texture(
            &wgpu::CopyExternalImageSourceInfo {
                source: wgpu::ExternalImageSource::HTMLCanvasElement(canvas),
                origin: wgpu::Origin2d::ZERO,
                flip_y: false,
            },
            wgpu::CopyExternalImageDestInfo {
                texture: &place.texture,
                mip_level: 0,
                origin: place.origin,
                aspect: wgpu::TextureAspect::All,
                color_space: wgpu::PredefinedColorSpace::Srgb,
                premultiplied_alpha: false,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    });
}

pub(crate) fn read(content: &str, read: &mut dyn FnMut(u64, u32, u32, &[u8])) -> bool {
    let Some((revision, picture)) = picture(content) else {
        return false;
    };
    let mut read_any = false;
    match picture {
        Picture::Frame(frame) => {
            read(revision, frame.width, frame.height, &frame.pixels);
            read_any = true;
        }
        Picture::Source(source) => source.read(&mut |width, height, pixels| {
            read(revision, width, height, pixels);
            read_any = true;
        }),
    }
    read_any
}

pub(crate) fn note_drawn(content: &str, wanted: ImageBox) {
    let Some(instance) = instance_of(content) else {
        return;
    };
    let mut registry = registry();
    let held = registry.drawn.entry(instance).or_insert([0.0; 2]);
    held[0] = held[0].max(wanted[0]);
    held[1] = held[1].max(wanted[1]);
}

pub fn take_drawn(instance: u64) -> Option<ImageBox> {
    registry().drawn.remove(&instance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_frame_key_includes_asset_and_time() {
        let content = still_content("asset://videos/intro.mp4", 1.2345);
        assert_eq!(
            content,
            "asterune://video-still/1235/asset://videos/intro.mp4"
        );
        assert_eq!(
            parse_still(&content),
            Some(("asset://videos/intro.mp4".to_owned(), 1.235))
        );
        assert_eq!(parse_still("asterune://video/3"), None);
    }

    #[test]
    fn publish_increments_revision_once_per_frame() {
        let frame = Arc::new(Frame {
            pts: 0.0,
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        });
        let instance = u64::MAX - 7;
        publish(instance, Arc::clone(&frame));
        let (first, _) = current(&live_content(instance)).unwrap();
        publish(instance, Arc::clone(&frame));
        assert_eq!(current(&live_content(instance)).unwrap().0, first);
        publish(instance, Arc::new((*frame).clone()));
        assert_eq!(current(&live_content(instance)).unwrap().0, first + 1);
        note_drawn(&live_content(instance), [10.0, 4.0]);
        note_drawn(&live_content(instance), [6.0, 8.0]);
        assert_eq!(take_drawn(instance), Some([10.0, 8.0]));
        assert_eq!(take_drawn(instance), None);
        retire(instance);
        assert!(!is_live(instance));
    }
}
