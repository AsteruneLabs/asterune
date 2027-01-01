use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 8] = b"ASTFRAME";
const VERSION: u32 = 2;
const SLOTS: usize = 3;
const HEADER: usize = 4096;
const SLOT_HEADERS: usize = 64;
const SLOT_HEADER: usize = 64;

pub const MAX_SIDE: u32 = 4094;

pub fn fit_frame(width: u32, height: u32, most_pixels: usize) -> (u32, u32) {
    let (width, height) = (width.max(16), height.max(16));
    let pixels = width as f64 * height as f64;
    let mut shrink = (f64::from(MAX_SIDE) / f64::from(width.max(height))).min(1.0);
    if most_pixels > 0 {
        shrink = shrink.min((most_pixels as f64 / pixels).sqrt());
    }
    if shrink >= 1.0 {
        return (width, height);
    }
    (
        ((f64::from(width) * shrink) as u32).clamp(16, MAX_SIDE),
        ((f64::from(height) * shrink) as u32).clamp(16, MAX_SIDE),
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbedConfig {
    pub frames: PathBuf,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl EmbedConfig {
    pub fn from_environment() -> Option<Self> {
        let text = asterune_env::EMBED.string()?;
        match serde_json::from_str(&text) {
            Ok(config) => Some(config),
            Err(error) => {
                tracing::warn!("{} is not readable: {error}", asterune_env::EMBED.name());
                None
            }
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum EmbedInput {
    Key {
        code: String,
        pressed: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        repeat: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Modifiers {
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeft,
    Button {
        button: u8,
        pressed: bool,
    },
    Wheel {
        x: f32,
        y: f32,
        #[serde(default)]
        pixels: bool,
    },
    Motion {
        dx: f32,
        dy: f32,
    },
    Text {
        text: String,
    },
    Preedit {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<(usize, usize)>,
    },
    Focus {
        focused: bool,
    },
    Resize {
        width: u32,
        height: u32,
        scale: f32,
    },
}

static INPUTS: Mutex<Vec<EmbedInput>> = Mutex::new(Vec::new());

fn inputs() -> std::sync::MutexGuard<'static, Vec<EmbedInput>> {
    INPUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn receive(record: &str) -> bool {
    if !record.starts_with("{\"embed\"") {
        return false;
    }
    #[derive(Deserialize)]
    struct Envelope {
        embed: Body,
    }
    #[derive(Deserialize)]
    struct Body {
        events: Vec<EmbedInput>,
    }
    match serde_json::from_str::<Envelope>(record) {
        Ok(envelope) => inputs().extend(envelope.embed.events),
        Err(error) => tracing::warn!("Unreadable embed control line: {error}"),
    }
    true
}

pub fn input_line(events: &[EmbedInput]) -> String {
    serde_json::json!({ "embed": { "events": events } }).to_string()
}

pub fn take_inputs() -> Vec<EmbedInput> {
    std::mem::take(&mut *inputs())
}

pub fn send(event: EmbedInput) {
    inputs().push(event);
}

pub fn channel_dir() -> PathBuf {
    let shm = Path::new("/dev/shm");
    if cfg!(target_os = "linux") && asterune_platform::fs::is_dir(shm) {
        shm.to_path_buf()
    } else {
        asterune_platform::fs::temp_dir()
    }
}

pub fn clock_nanos() -> u64 {
    asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    pub began: u64,
    pub written: u64,
    pub taken: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EmbedFrame {
    pub info: FrameInfo,
    pub pixels: Vec<u8>,
}

pub struct FrameChannel {
    map: memmap2::MmapMut,
    capacity: usize,
    path: PathBuf,
    serial: u64,
    shown: Mutex<Option<Shown>>,
}

#[derive(Clone, Copy)]
struct Shown {
    slot: usize,
    info: FrameInfo,
    sequence: u64,
}

const LATEST: usize = 24;
const CLAIM: usize = 32;
const INTERVAL: usize = 40;
const TAKEN: usize = 48;
const NEXT_TAKE: usize = 56;

/// # Safety
/// As for [`memmap2::MmapMut::map_mut`].
#[cfg(not(target_family = "wasm"))]
unsafe fn map(file: &asterune_platform::fs::File) -> std::io::Result<memmap2::MmapMut> {
    unsafe { memmap2::MmapMut::map_mut(file) }
}

#[cfg(target_family = "wasm")]
unsafe fn map(_file: &asterune_platform::fs::File) -> std::io::Result<memmap2::MmapMut> {
    Err(std::io::ErrorKind::Unsupported.into())
}

impl FrameChannel {
    pub fn create(path: &Path, max_pixels: usize) -> std::io::Result<Self> {
        let capacity = (max_pixels * 4).next_multiple_of(4096);
        let file = asterune_platform::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        let length = HEADER + SLOTS * capacity;
        if let Err(error) = allocate(&file, length) {
            drop(file);
            let _ = asterune_platform::fs::remove_file(path);
            return Err(error);
        }
        // SAFETY: the file is ours and stays mapped while the channel
        // lives; the game maps it too, and every shared word is read and
        // written through atomics (the pixels under the slot's claim and
        // sequence).
        let mut map = unsafe { map(&file)? };
        map[..8].copy_from_slice(MAGIC);
        map[8..12].copy_from_slice(&VERSION.to_le_bytes());
        map[12..16].copy_from_slice(&(SLOTS as u32).to_le_bytes());
        map[16..24].copy_from_slice(&(capacity as u64).to_le_bytes());
        Ok(Self::mapped(map, capacity, path))
    }

    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = asterune_platform::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        // SAFETY: as in `create`.
        let map = unsafe { map(&file)? };
        let invalid =
            |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_owned());
        if map.len() < HEADER || &map[..8] != MAGIC {
            return Err(invalid("not a frame channel"));
        }
        if u32::from_le_bytes(map[8..12].try_into().unwrap_or_default()) != VERSION {
            return Err(invalid("a frame channel of another version"));
        }
        let capacity = u64::from_le_bytes(map[16..24].try_into().unwrap_or_default()) as usize;
        if map.len() < HEADER + SLOTS * capacity {
            return Err(invalid("a frame channel shorter than it says"));
        }
        Ok(Self::mapped(map, capacity, path))
    }

    fn mapped(map: memmap2::MmapMut, capacity: usize, path: &Path) -> Self {
        let mut channel = Self {
            map,
            capacity,
            path: path.to_path_buf(),
            serial: 0,
            shown: Mutex::new(None),
        };
        channel.serial = channel.word(LATEST).load(Ordering::Acquire) >> 8;
        channel
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn max_pixels(&self) -> usize {
        self.capacity / 4
    }

    fn word(&self, offset: usize) -> &AtomicU64 {
        debug_assert!(offset.is_multiple_of(8) && offset + 8 <= HEADER);
        // SAFETY: inside the header, 8-aligned (the map is page-aligned),
        // and only ever touched as an atomic.
        unsafe { &*self.map.as_ptr().add(offset).cast::<AtomicU64>() }
    }

    fn slot_word(&self, slot: usize, field: usize) -> &AtomicU64 {
        self.word(SLOT_HEADERS + slot * SLOT_HEADER + field * 8)
    }

    fn slot_bytes(&self, slot: usize, bytes: usize) -> &[u8] {
        let start = HEADER + slot * self.capacity;
        &self.map[start..start + bytes]
    }

    pub fn interval(&self) -> Option<asterune_platform::time::Duration> {
        match self.word(INTERVAL).load(Ordering::Relaxed) {
            0 => None,
            nanos => Some(asterune_platform::time::Duration::from_nanos(nanos)),
        }
    }

    pub fn set_interval(&self, interval: Option<asterune_platform::time::Duration>) {
        let nanos = interval.map_or(0, |interval| (interval.as_nanos() as u64).max(1));
        self.word(INTERVAL).store(nanos, Ordering::Relaxed);
    }

    pub fn taken(&self) -> u64 {
        self.word(TAKEN).load(Ordering::Relaxed)
    }

    pub fn set_next_take(&self, at: Option<u64>) {
        self.word(NEXT_TAKE)
            .store(at.unwrap_or(0), Ordering::Relaxed);
    }

    pub fn next_take(&self) -> Option<u64> {
        match self.word(NEXT_TAKE).load(Ordering::Relaxed) {
            0 => None,
            at => Some(at),
        }
    }

    pub fn write_rows(
        &mut self,
        width: u32,
        height: u32,
        began: u64,
        rows: &[u8],
        stride: usize,
    ) -> bool {
        let row_bytes = width as usize * 4;
        let bytes = row_bytes * height as usize;
        if width == 0
            || height == 0
            || bytes > self.capacity
            || stride < row_bytes
            || rows.len() < stride * (height as usize - 1) + row_bytes
        {
            return false;
        }
        let latest = self.word(LATEST).load(Ordering::Relaxed);
        let newest = (latest >> 8 > 0).then_some((latest & 0xff) as usize);
        let Some(slot) = (0..SLOTS)
            .filter(|slot| Some(*slot) != newest)
            .find(|slot| self.begin_write(*slot))
        else {
            return false;
        };
        let start = HEADER + slot * self.capacity;
        let out = &mut self.map[start..start + bytes];
        if stride == row_bytes {
            out.copy_from_slice(&rows[..bytes]);
        } else {
            for (y, row) in out.chunks_exact_mut(row_bytes).enumerate() {
                row.copy_from_slice(&rows[y * stride..y * stride + row_bytes]);
            }
        }
        self.serial += 1;
        let serial = self.serial;
        self.slot_word(slot, 1).store(
            u64::from(width) | (u64::from(height) << 32),
            Ordering::Relaxed,
        );
        self.slot_word(slot, 2).store(serial, Ordering::Relaxed);
        self.slot_word(slot, 3).store(began, Ordering::Relaxed);
        self.slot_word(slot, 4)
            .store(clock_nanos(), Ordering::Relaxed);
        let sequence = self.slot_word(slot, 0);
        sequence.store(sequence.load(Ordering::Relaxed) + 1, Ordering::Release);
        self.word(LATEST)
            .store((serial << 8) | slot as u64, Ordering::Release);
        true
    }

    fn begin_write(&self, slot: usize) -> bool {
        let sequence = self.slot_word(slot, 0);
        let even = sequence.load(Ordering::Relaxed) & !1;
        sequence.store(even | 1, Ordering::SeqCst);
        if self.word(CLAIM).load(Ordering::SeqCst) == slot as u64 + 1 {
            sequence.store(even, Ordering::Release);
            return false;
        }
        true
    }

    pub fn take_newer(&self) -> Option<FrameInfo> {
        let mut shown = self
            .shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let since = shown.map_or(0, |shown| shown.info.serial);
        let mut moved = false;
        for _ in 0..4 {
            let latest = self.word(LATEST).load(Ordering::Acquire);
            let (serial, slot) = (latest >> 8, (latest & 0xff) as usize);
            if serial == 0 || serial <= since || slot >= SLOTS {
                break;
            }
            moved = true;
            self.word(CLAIM).store(slot as u64 + 1, Ordering::SeqCst);
            let sequence = self.slot_word(slot, 0).load(Ordering::SeqCst);
            if sequence & 1 == 1 || self.slot_word(slot, 2).load(Ordering::Acquire) != serial {
                continue;
            }
            let size = self.slot_word(slot, 1).load(Ordering::Relaxed);
            let (width, height) = (size as u32, (size >> 32) as u32);
            if width == 0 || height == 0 || width as usize * height as usize * 4 > self.capacity {
                break;
            }
            let info = FrameInfo {
                serial,
                width,
                height,
                began: self.slot_word(slot, 3).load(Ordering::Relaxed),
                written: self.slot_word(slot, 4).load(Ordering::Relaxed),
                taken: clock_nanos(),
            };
            *shown = Some(Shown {
                slot,
                info,
                sequence,
            });
            self.word(TAKEN).store(serial, Ordering::Relaxed);
            return Some(info);
        }
        if !moved {
            return None;
        }
        let Some(previous) = *shown else {
            self.word(CLAIM).store(0, Ordering::SeqCst);
            return None;
        };
        self.word(CLAIM)
            .store(previous.slot as u64 + 1, Ordering::SeqCst);
        if self.slot_word(previous.slot, 0).load(Ordering::SeqCst) != previous.sequence {
            self.word(CLAIM).store(0, Ordering::SeqCst);
            *shown = None;
        }
        None
    }

    /// The frame taken last and its pixels (RGBA, top row first, `width *
    /// 4` bytes a row), read in place; `None` before the first. The frame
    /// stays claimed while `read` runs: a [`take_newer`](Self::take_newer)
    /// meanwhile (another thread) waits for it, or the game could write
    /// over the pixels being read. `read` must not use this channel.
    pub fn with_shown<R>(&self, read: impl FnOnce(FrameInfo, &[u8]) -> R) -> Option<R> {
        let guard = self
            .shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let shown = (*guard)?;
        let bytes = shown.info.width as usize * shown.info.height as usize * 4;
        let answer = read(shown.info, self.slot_bytes(shown.slot, bytes));
        drop(guard);
        Some(answer)
    }

    pub fn shown(&self) -> Option<FrameInfo> {
        self.shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .map(|shown| shown.info)
    }

    pub fn read_newer(&self) -> Option<EmbedFrame> {
        self.take_newer()?;
        self.with_shown(|info, pixels| EmbedFrame {
            info,
            pixels: pixels.to_vec(),
        })
    }
}

fn allocate(file: &asterune_platform::fs::File, length: usize) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: a plain system call on a descriptor this function borrows.
        let error = unsafe { libc::posix_fallocate(file.as_raw_fd(), 0, length as libc::off_t) };
        match error {
            0 => return Ok(()),
            libc::EOPNOTSUPP | libc::EINVAL => {}
            error => return Err(std::io::Error::from_raw_os_error(error)),
        }
    }
    file.set_len(length as u64)
}

#[cfg(test)]
mod tests;
