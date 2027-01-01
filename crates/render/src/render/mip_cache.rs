use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use super::compressed::CompressedTexture;
use super::mip_chain::MipContent;

const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRY: u64 = 32 * 1024 * 1024;
const VERSION: &[u8] = b"asterune-lanczos3-linear-coverage12-premultiplied-v2";
const MAX_STAND_IN_BYTES: u64 = 32 * 1024 * 1024;
const STAND_IN_VERSION: &[u8] = b"asterune-stand-in-1";
const MAX_BLOCK_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const BLOCK_VERSION: &[u8] = b"asterune-bc7-1";
static BLOCK_WRITES: AtomicU64 = AtomicU64::new(0);
static STAND_IN_WRITES: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static WRITTEN_BYTES: AtomicU64 = AtomicU64::new(0);

pub(super) fn statistics() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

pub(super) struct MipCache {
    path: PathBuf,
    sizes: Vec<(u32, u32)>,
    bytes: usize,
}

impl MipCache {
    pub(super) fn note(&self, hit: bool) {
        if hit { &HITS } else { &MISSES }.fetch_add(1, Ordering::Relaxed);
    }
    pub(super) fn for_image(image: &image::RgbaImage, content: MipContent) -> Option<Self> {
        Self::in_directory(&directory("texture-mips")?, image, content)
    }

    fn in_directory(root: &Path, image: &image::RgbaImage, content: MipContent) -> Option<Self> {
        let (mut w, mut h) = image.dimensions();
        let mut sizes = Vec::new();
        let mut bytes = 0usize;
        for _ in 0..w.max(h).max(1).ilog2() {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            bytes = bytes.checked_add((w as usize).checked_mul(h as usize)?.checked_mul(4)?)?;
            sizes.push((w, h));
        }
        if bytes == 0 || bytes as u64 > MAX_ENTRY {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(VERSION);
        hash.update(image.width().to_le_bytes());
        hash.update(image.height().to_le_bytes());
        hash.update([tag(content)]);
        hash.update(image.as_raw());
        Some(Self {
            path: root.join(format!("{}.zst", hex::encode(hash.finalize()))),
            sizes,
            bytes,
        })
    }

    pub(super) fn read(&self) -> Option<Vec<image::RgbaImage>> {
        let file = asterune_platform::fs::File::open(&self.path).ok()?;
        if file.metadata().ok()?.len() > MAX_ENTRY {
            return None;
        }
        let decoder = zstd::stream::read::Decoder::new(file).ok()?;
        let mut raw = Vec::with_capacity(self.bytes);
        decoder
            .take(self.bytes as u64 + 1)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() != self.bytes {
            return None;
        }
        touch(&self.path);
        let mut at = 0;
        self.sizes
            .iter()
            .map(|&(w, h)| {
                let end = at + w as usize * h as usize * 4;
                let image = image::RgbaImage::from_raw(w, h, raw[at..end].to_vec());
                at = end;
                image
            })
            .collect()
    }

    pub(super) fn write(&self, levels: &[image::RgbaImage]) {
        let Some(root) = self.path.parent() else {
            return;
        };
        let save = || -> std::io::Result<()> {
            asterune_platform::fs::create_dir_all(root)?;
            asterune_fs::atomic::Options::default()
                .sync(false)
                .write_with(&self.path, |file| {
                    let mut encoder = zstd::stream::write::Encoder::new(file, 1)?;
                    encoder.include_checksum(true)?;
                    for level in levels {
                        encoder.write_all(level.as_raw())?;
                    }
                    encoder.finish()?;
                    Ok(())
                })
        };
        if save().is_err() {
            return;
        }
        let added = asterune_platform::fs::metadata(&self.path).map_or(0, |m| m.len());
        if WRITES.fetch_add(1, Ordering::Relaxed).is_multiple_of(32)
            || WRITTEN_BYTES.fetch_add(added, Ordering::Relaxed) + added > 8 * 1024 * 1024
        {
            prune(root, MAX_BYTES);
            WRITTEN_BYTES.store(0, Ordering::Relaxed);
        }
    }
}

fn tag(content: MipContent) -> u8 {
    match content {
        MipContent::Color => 0,
        MipContent::Linear => 1,
        MipContent::Normal => 2,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub static TEST_DIRECTORY: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

fn directory(name: &str) -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    let root = TEST_DIRECTORY.lock().ok()?.clone();
    #[cfg(not(any(test, feature = "test-support")))]
    let root = asterune_player_meta::directory_for(
        &asterune_player_meta::ApplicationMetadata::asterune_client(),
    );
    Some(root?.join(name))
}

fn touch(path: &Path) {
    if let Ok(file) = asterune_platform::fs::File::options()
        .append(true)
        .open(path)
    {
        let _ = file.set_modified(asterune_platform::time::SystemTime::now());
    }
}

pub(super) struct StandInCache(PathBuf);

impl StandInCache {
    pub(super) fn of(encoded: &[u8]) -> Option<Self> {
        Some(Self::in_directory(
            &directory("texture-stand-ins")?,
            encoded,
        ))
    }

    fn in_directory(root: &Path, encoded: &[u8]) -> Self {
        let mut hash = Sha256::new();
        hash.update(STAND_IN_VERSION);
        hash.update(encoded);
        Self(root.join(format!("{}.zst", hex::encode(hash.finalize()))))
    }

    pub(super) fn read(&self) -> Option<image::RgbaImage> {
        let raw =
            zstd::stream::decode_all(asterune_platform::fs::File::open(&self.0).ok()?).ok()?;
        let (size, texels) = raw.split_first_chunk::<8>()?;
        let side = |at: usize| u32::from_le_bytes(size[at..at + 4].try_into().expect("four bytes"));
        let (width, height) = (side(0), side(4));
        if (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?
            != texels.len()
        {
            return None;
        }
        touch(&self.0);
        image::RgbaImage::from_raw(width, height, texels.to_vec())
    }

    pub(super) fn write(&self, picture: &image::RgbaImage) {
        let Some(root) = self.0.parent() else {
            return;
        };
        let mut raw = Vec::with_capacity(8 + picture.as_raw().len());
        raw.extend(picture.width().to_le_bytes());
        raw.extend(picture.height().to_le_bytes());
        raw.extend(picture.as_raw());
        let saved = asterune_platform::fs::create_dir_all(root)
            .and_then(|()| zstd::stream::encode_all(&raw[..], 1))
            .and_then(|bytes| {
                asterune_fs::atomic::Options::default()
                    .sync(false)
                    .write_with(&self.0, |file| file.write_all(&bytes))
            });
        if saved.is_ok()
            && STAND_IN_WRITES
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(256)
        {
            prune(root, MAX_STAND_IN_BYTES);
        }
    }
}

pub struct BlockCache(PathBuf);

impl BlockCache {
    pub fn of(encoded: &[u8], content: MipContent) -> Option<Self> {
        let root = directory("texture-blocks")?;
        if !super::compressed::block_compression()
            || !(super::compressed::has_encoder() || asterune_platform::fs::is_dir(&root))
        {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(BLOCK_VERSION);
        hash.update([tag(content)]);
        hash.update(encoded);
        Some(Self(
            root.join(format!("{}.zst", hex::encode(hash.finalize()))),
        ))
    }

    pub fn is_kept(&self) -> bool {
        asterune_platform::fs::is_file(&self.0)
    }

    pub fn read(&self) -> Option<CompressedTexture> {
        let file = asterune_platform::fs::File::open(&self.0).ok()?;
        let texture = zstd::stream::decode_all(file)
            .ok()
            .and_then(|dds| CompressedTexture::from_dds(&dds).ok());
        match texture {
            Some(_) => touch(&self.0),
            None => drop(asterune_platform::fs::remove_file(&self.0)),
        }
        texture
    }

    pub fn write(&self, texture: &CompressedTexture) {
        let (Some(root), Some(dds)) = (self.0.parent(), texture.to_dds()) else {
            return;
        };
        let saved = asterune_platform::fs::create_dir_all(root).and_then(|()| {
            asterune_fs::atomic::Options::default()
                .sync(false)
                .write_with(&self.0, |file| {
                    let mut encoder = zstd::stream::write::Encoder::new(file, 1)?;
                    encoder.include_checksum(true)?;
                    encoder.write_all(&dds)?;
                    encoder.finish()?;
                    Ok(())
                })
        });
        if saved.is_ok()
            && BLOCK_WRITES
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(32)
        {
            prune(root, MAX_BLOCK_BYTES);
        }
    }
}

fn prune(root: &Path, most: u64) {
    let Ok(entries) = asterune_platform::fs::read_dir(root) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            if entry.path().extension()? == "tmp" {
                if metadata.modified().ok()?.elapsed().ok()?.as_secs() > 60 {
                    let _ = asterune_platform::fs::remove_file(entry.path());
                }
                return None;
            }
            if entry.path().extension()? != "zst" {
                return None;
            }
            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect();
    let mut bytes: u64 = files.iter().map(|f| f.1).sum();
    if bytes <= most {
        return;
    }
    files.sort_unstable_by_key(|f| f.0);
    for (_, size, path) in files {
        if bytes <= most {
            break;
        }
        if asterune_platform::fs::remove_file(path).is_ok() {
            bytes = bytes.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_cache_keys_on_bytes_and_role() {
        use super::super::compressed;
        let root = asterune_testkit::scratch("blocks-kept");
        *TEST_DIRECTORY.lock().unwrap() = Some(root.clone());
        compressed::BLOCK_COMPRESSION.store(true, Ordering::Relaxed);
        let _encoder = compressed::EncoderScope::new(compressed::test_encoder);
        let picture = image::RgbaImage::from_pixel(256, 256, image::Rgba([200, 100, 50, 254]));
        let texture = CompressedTexture::encode(
            &[std::sync::Arc::new(picture.clone())],
            compressed::Effort::Quick,
        )
        .unwrap();
        let of = |bytes: &[u8], content| BlockCache::of(bytes, content).unwrap();
        assert!(of(b"one", MipContent::Color).read().is_none());
        of(b"one", MipContent::Color).write(&texture);
        let read = of(b"one", MipContent::Color).read().unwrap();
        assert_eq!(read.decode().unwrap(), picture);
        assert!(!of(b"one", MipContent::Normal).is_kept());
        assert!(!of(b"two", MipContent::Color).is_kept());

        let file = &of(b"one", MipContent::Color).0;
        let mut bytes = asterune_platform::fs::read(file).unwrap();
        bytes.truncate(bytes.len() / 2);
        asterune_platform::fs::write(file, bytes).unwrap();
        assert!(of(b"one", MipContent::Color).read().is_none(), "cut short");
        assert!(!of(b"one", MipContent::Color).is_kept(), "made again");
        *TEST_DIRECTORY.lock().unwrap() = None;
    }
    #[test]
    fn prune_drops_mips_unread_longest() {
        let root = asterune_testkit::scratch("mips-pruned");
        let day = |ago: u64| {
            asterune_platform::time::SystemTime::now()
                - asterune_platform::time::Duration::from_secs(ago * 86_400)
        };
        let entries: Vec<MipCache> = (0..3u8)
            .map(|shade| {
                let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([shade; 4]));
                let entry = MipCache::in_directory(&root, &image, MipContent::Color).unwrap();
                entry.write(&super::super::mip_chain::mip_chain(
                    &image,
                    MipContent::Color,
                ));
                let file = asterune_platform::fs::File::options()
                    .append(true)
                    .open(&entry.path)
                    .unwrap();
                file.set_modified(day(9 - u64::from(shade))).unwrap();
                entry
            })
            .collect();
        assert!(entries[0].read().is_some());
        let size = |entry: &MipCache| asterune_platform::fs::metadata(&entry.path).unwrap().len();
        prune(&root, size(&entries[0]) + size(&entries[2]));
        assert_eq!(
            entries.iter().map(|e| e.path.exists()).collect::<Vec<_>>(),
            [true, false, true]
        );
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn placeholder_cache_keys_by_stored_bytes() {
        let root = asterune_testkit::scratch("stand-ins");
        let small = image::RgbaImage::from_fn(5, 3, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let kept = StandInCache::in_directory(&root, b"a picture");
        assert!(kept.read().is_none());
        kept.write(&small);
        assert_eq!(kept.read().unwrap(), small);
        assert!(
            StandInCache::in_directory(&root, b"another")
                .read()
                .is_none()
        );
        let cut = zstd::stream::encode_all(&[5, 0, 0, 0, 3, 0, 0, 0, 1][..], 1).unwrap();
        asterune_platform::fs::write(&kept.0, cut).unwrap();
        assert!(kept.read().is_none());
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mip_cache_rejects_corrupt_entries() {
        let root = asterune_testkit::scratch("mips");
        let mut image = image::RgbaImage::from_pixel(8, 4, image::Rgba([70, 140, 200, 255]));
        let entry = MipCache::in_directory(&root, &image, MipContent::Color).unwrap();
        let levels = super::super::mip_chain::mip_chain(&image, MipContent::Color);
        assert!(entry.read().is_none());
        entry.write(&levels);
        assert_eq!(entry.read().unwrap(), levels);
        let normal = MipCache::in_directory(&root, &image, MipContent::Normal).unwrap();
        assert_ne!(entry.path, normal.path);
        image.get_pixel_mut(0, 0).0[0] += 1;
        let edited = MipCache::in_directory(&root, &image, MipContent::Color).unwrap();
        assert_ne!(entry.path, edited.path);
        assert!(edited.read().is_none());
        asterune_platform::fs::write(&entry.path, b"broken").unwrap();
        assert!(entry.read().is_none());
        entry.write(&levels);
        assert_eq!(entry.read().unwrap(), levels);
        let abandoned = root.join("abandoned.tmp");
        let recent = root.join("active.tmp");
        let old = asterune_platform::time::SystemTime::now()
            - asterune_platform::time::Duration::from_secs(120);
        let file = asterune_platform::fs::File::create(&abandoned).unwrap();
        file.set_times(asterune_platform::fs::FileTimes::new().set_modified(old))
            .unwrap();
        drop(file);
        asterune_platform::fs::write(&recent, b"still writing").unwrap();
        prune(&root, MAX_BYTES);
        assert!(
            !abandoned.exists(),
            "stopped playtests leave no permanent partial cache"
        );
        assert!(recent.exists(), "concurrent writes are left alone");
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
