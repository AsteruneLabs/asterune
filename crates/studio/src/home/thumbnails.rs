use asterune_platform::fs;
use asterune_platform::time::{Duration, Instant, SystemTime};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use asterune_engine::remote::Pixels;

use crate::atomic_file;

pub const WIDTH: u32 = 640;
pub const HEIGHT: u32 = 360;
const QUALITY: u8 = 84;
const TOOLBAR_BAND: f32 = 48.0;
const EDGE: f32 = 6.0;
const SMALLEST: f32 = 160.0;

pub fn path(root: &Path) -> PathBuf {
    root.join(".asterune").join("thumbnail.jpg")
}

pub fn taken(root: &Path) -> Option<SystemTime> {
    fs::metadata(path(root)).ok()?.modified().ok()
}

pub fn scene_path(root: &Path, key: &str) -> PathBuf {
    root.join(".asterune")
        .join("thumbnails")
        .join("scenes")
        .join(format!("{}.jpg", key.replace(':', "/")))
}

pub fn published(file: &Path, tag: &str) -> Option<String> {
    use std::hash::{Hash, Hasher};
    static PUBLISHED: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
        std::sync::Mutex::new(None);
    let stamp = fs::metadata(file)
        .ok()?
        .modified()
        .ok()?
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    let id = format!(
        "{}{tag}-{:016x}-{stamp}",
        asterune_engine::GENERATED_SCHEME,
        hasher.finish()
    );
    let fresh = PUBLISHED
        .lock()
        .map(|mut known| known.get_or_insert_default().insert(id.clone()))
        .unwrap_or(false);
    if fresh {
        let file = file.to_path_buf();
        let published = id.clone();
        let publish = move || {
            let Some(picture) = fs::read(&file)
                .ok()
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
            else {
                return;
            };
            let picture = picture.to_rgba8();
            let (width, height) = picture.dimensions();
            asterune_engine::publish_generated_image(&published, width, height, picture.into_raw());
        };
        if asterune_platform::HAS_THREADS {
            let _ = asterune_platform::thread::start("picture", publish);
        } else {
            publish();
        }
    }
    Some(id)
}

pub fn crop(frame: (u32, u32), rect: [f32; 4]) -> Option<[u32; 4]> {
    if frame.0 == 0
        || frame.1 == 0
        || rect.iter().any(|value| !value.is_finite())
        || rect[2] <= 0.0
        || rect[3] <= 0.0
    {
        return None;
    }
    let (width, height) = (frame.0 as f32, frame.1 as f32);
    let left = (rect[0] + EDGE).clamp(0.0, width);
    let top = (rect[1] + TOOLBAR_BAND).clamp(0.0, height);
    let right = (rect[0] + rect[2] - EDGE).clamp(0.0, width);
    let bottom = (rect[1] + rect[3] - EDGE).clamp(0.0, height);
    let (mut w, mut h) = (right - left, bottom - top);
    if w < SMALLEST || h < SMALLEST * 9.0 / 16.0 {
        return None;
    }
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let (mut x, mut y) = (left, top);
    if w / h > aspect {
        let cut = w - h * aspect;
        x += cut / 2.0;
        w -= cut;
    } else {
        let cut = h - w / aspect;
        y += cut / 2.0;
        h -= cut;
    }
    Some([x as u32, y as u32, (w as u32).max(1), (h as u32).max(1)])
}

pub fn write(root: &Path, pixels: &Pixels, rect: [f32; 4], scene: Option<&str>) -> Result<()> {
    let (frame_width, frame_height, rgba) = pixels;
    let [x, y, w, h] = crop((*frame_width, *frame_height), rect)
        .ok_or_else(|| anyhow!("viewport is too small to capture a thumbnail"))?;
    let frame = image::RgbaImage::from_raw(*frame_width, *frame_height, rgba.clone())
        .ok_or_else(|| anyhow!("frame dimensions do not match pixel buffer length"))?;
    let cut = image::imageops::crop_imm(&frame, x, y, w, h).to_image();
    let small = image::imageops::resize(&cut, WIDTH, HEIGHT, image::imageops::FilterType::Triangle);
    let rgb = image::DynamicImage::ImageRgba8(small).to_rgb8();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY).encode_image(&rgb)?;
    for file in std::iter::once(path(root)).chain(scene.map(|key| scene_path(root, key))) {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_file::write(&file, &bytes)?;
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct Thumbnails {
    due: Option<Instant>,
    last: Option<Instant>,
}

impl Thumbnails {
    pub const AFTER_SAVE: Duration = Duration::from_secs(1);
    pub const AFTER_OPEN: Duration = Duration::from_secs(5);
    pub const SPACING: Duration = Duration::from_secs(30);

    pub fn opened(root: &Path) -> Self {
        Self {
            due: (!fs::is_file(path(root))).then(|| Instant::now() + Self::AFTER_OPEN),
            last: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn due_now() -> Self {
        Self {
            due: Some(Instant::now()),
            last: None,
        }
    }

    pub fn scene_opened(&mut self, root: &Path, key: &str) {
        if fs::is_file(scene_path(root, key)) {
            return;
        }
        let at = Instant::now() + Self::AFTER_OPEN;
        self.due = Some(self.due.map_or(at, |due| due.min(at)));
    }

    pub fn saved(&mut self) {
        let at = Instant::now() + Self::AFTER_SAVE;
        let spaced = self.last.map(|last| last + Self::SPACING);
        self.due = Some(spaced.map_or(at, |spaced| spaced.max(at)));
    }

    pub fn take_now(&mut self, now: Instant, ready: bool) -> bool {
        if ready && self.due.is_some_and(|due| now >= due) {
            self.due = None;
            self.last = Some(now);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_uses_16_9_view_without_toolbars() {
        let [x, y, w, h] = crop((1600, 900), [234.0, 165.0, 1048.0, 490.0]).unwrap();
        assert_eq!(y, (165.0 + TOOLBAR_BAND) as u32, "below the toolbars");
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.02);
        assert!(x > 234 && x + w < 234 + 1048);
        let [_, _, w, h] = crop((1000, 1000), [0.0, 0.0, 500.0, 900.0]).unwrap();
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.02);
        let [x, y, w, h] = crop((800, 600), [400.0, 300.0, 2000.0, 2000.0]).unwrap();
        assert!(x + w <= 800 && y + h <= 600);
        assert!(
            crop((1600, 900), [0.0, 0.0, 100.0, 100.0]).is_none(),
            "too small"
        );
        assert!(crop((0, 0), [0.0, 0.0, 800.0, 600.0]).is_none());
        assert!(crop((800, 600), [f32::NAN, 0.0, 800.0, 600.0]).is_none());
        assert!(crop((800, 600), [0.0, 0.0, f32::INFINITY, 600.0]).is_none());
        assert!(crop((800, 600), [0.0, 0.0, -800.0, 600.0]).is_none());
    }

    #[test]
    fn thumbnail_saves_to_project() {
        let root = asterune_testkit::scratch("thumbnail");
        let (width, height) = (800u32, 600u32);
        let rgba: Vec<u8> = (0..width * height)
            .flat_map(|index| [(index % 251) as u8, 90, 200, 255])
            .collect();
        write(
            &root,
            &(width, height, rgba),
            [0.0, 0.0, 800.0, 600.0],
            Some("@kit/props:Crate"),
        )
        .unwrap();
        let picture = image::open(path(&root)).unwrap();
        assert_eq!((picture.width(), picture.height()), (WIDTH, HEIGHT));
        assert!(taken(&root).is_some());
        let scene = root.join(".asterune/thumbnails/scenes/@kit/props/Crate.jpg");
        assert_eq!(scene_path(&root, "@kit/props:Crate"), scene);
        assert_eq!(fs::read(&scene).unwrap(), fs::read(path(&root)).unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_throttles_thumbnail_updates() {
        let root = asterune_testkit::scratch("thumbnail-due");
        let mut thumbnails = Thumbnails::opened(&root);
        let now = Instant::now();
        assert!(!thumbnails.take_now(now, true), "not straight away");
        let later = now + Thumbnails::AFTER_OPEN + Duration::from_millis(10);
        assert!(
            !thumbnails.take_now(later, false),
            "not while something is selected"
        );
        assert!(
            thumbnails.take_now(later, true),
            "a project without one gets one"
        );
        assert!(!thumbnails.take_now(later, true), "once");

        thumbnails.saved();
        let soon = Instant::now() + Thumbnails::AFTER_SAVE + Duration::from_millis(10);
        assert!(
            !thumbnails.take_now(soon, true),
            "spaced out after the last one"
        );
        let spaced = later + Thumbnails::SPACING + Duration::from_millis(10);
        assert!(thumbnails.take_now(spaced.max(soon), true));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scene_open_generates_missing_thumbnail() {
        let root = asterune_testkit::scratch("thumbnail-scene");
        fs::create_dir_all(scene_path(&root, "lobby").parent().unwrap()).unwrap();
        fs::write(scene_path(&root, "lobby"), b"jpg").unwrap();
        fs::write(path(&root), b"jpg").unwrap();
        let mut thumbnails = Thumbnails::opened(&root);
        thumbnails.scene_opened(&root, "lobby");
        let later = Instant::now() + Thumbnails::AFTER_OPEN + Duration::from_millis(10);
        assert!(!thumbnails.take_now(later, true), "lobby has its picture");
        thumbnails.scene_opened(&root, "vault");
        assert!(thumbnails.take_now(later, true), "vault has none");
        fs::remove_dir_all(root).unwrap();
    }
}
