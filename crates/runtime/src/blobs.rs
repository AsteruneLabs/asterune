use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

pub const BLOBS_DIRECTORY: &str = "blobs";
pub const PRIVATE_DIRECTORY: &str = ".asterune";
pub const CACHE_DIRECTORY: &str = ".asterune/cache";

const MAGIC: [u8; 8] = *b"ASTB\r\n\x1a\n";
const VERSION: u16 = 1;
const HEADER_LEN: usize = 8 + 2 + 2 + 8;
const LEVEL: i32 = 3;
pub const MAX_BLOB_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BlobHash(pub [u8; 16]);

impl BlobHash {
    pub fn of(bytes: &[u8]) -> Self {
        let digest = if bytes.len() >= 128 * 1024 {
            let mut hasher = blake3::Hasher::new();
            hasher.update_rayon(bytes);
            hasher.finalize()
        } else {
            blake3::hash(bytes)
        };
        let mut out = [0u8; 16];
        out.copy_from_slice(&digest.as_bytes()[..16]);
        Self(out)
    }

    pub fn to_hex(self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(32);
        for byte in self.0 {
            text.push(DIGITS[usize::from(byte >> 4)] as char);
            text.push(DIGITS[usize::from(byte & 15)] as char);
        }
        text
    }

    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 32 {
            return None;
        }
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        let mut out = [0u8; 16];
        for (index, [high, low]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            out[index] = (digit(*high)? << 4) | digit(*low)?;
        }
        Some(Self(out))
    }
}

impl std::fmt::Display for BlobHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum BlobKind {
    Mesh,
    Csg,
    Deform,
}

impl BlobKind {
    pub const ALL: [Self; 3] = [Self::Mesh, Self::Csg, Self::Deform];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mesh => "mesh",
            Self::Csg => "csg",
            Self::Deform => "deform",
        }
    }

    pub fn from_byte(byte: u8) -> Option<Self> {
        Self::ALL.get(usize::from(byte)).copied()
    }

    pub fn from_extension(extension: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.extension() == extension)
    }

    fn code(self) -> u16 {
        match self {
            Self::Mesh => 1,
            Self::Csg => 2,
            Self::Deform => 3,
        }
    }

    fn from_code(code: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.code() == code)
    }
}

#[derive(Debug)]
pub enum BlobError {
    Missing(PathBuf),
    Io(PathBuf, std::io::Error),
    Corrupt(PathBuf, &'static str),
}

impl std::fmt::Display for BlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "missing blob {}", path.display()),
            Self::Io(path, error) => write!(f, "cannot read blob {}: {error}", path.display()),
            Self::Corrupt(path, what) => write!(f, "corrupt blob {}: {what}", path.display()),
        }
    }
}

impl std::error::Error for BlobError {}

pub fn encode_file(kind: BlobKind, bytes: &[u8]) -> Vec<u8> {
    let compressed = zstd::bulk::compress(bytes, LEVEL).expect("zstd into a Vec cannot fail");
    let mut out = Vec::with_capacity(HEADER_LEN + compressed.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&kind.code().to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&compressed);
    out
}

pub fn decode_file(file: &[u8]) -> Result<(BlobKind, Vec<u8>), &'static str> {
    if file.len() < HEADER_LEN || file[..8] != MAGIC {
        return Err("not a blob file");
    }
    let version = u16::from_le_bytes([file[8], file[9]]);
    if version != VERSION {
        return Err("unsupported blob version");
    }
    let kind =
        BlobKind::from_code(u16::from_le_bytes([file[10], file[11]])).ok_or("unknown blob kind")?;
    let length = u64::from_le_bytes(file[12..20].try_into().unwrap());
    if length > MAX_BLOB_BYTES {
        return Err("blob length past the limit");
    }
    let bytes = zstd::bulk::decompress(&file[HEADER_LEN..], length as usize)
        .map_err(|_| "blob does not decompress")?;
    if bytes.len() as u64 != length {
        return Err("blob length does not match its header");
    }
    Ok((kind, bytes))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn of_project(project: &Path) -> Self {
        Self {
            root: project.join(BLOBS_DIRECTORY),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, kind: BlobKind, hash: BlobHash) -> PathBuf {
        let hex = hash.to_hex();
        self.root
            .join(&hex[..2])
            .join(format!("{hex}.{}", kind.extension()))
    }

    pub fn contains(&self, kind: BlobKind, hash: BlobHash) -> bool {
        asterune_platform::fs::is_file(self.path(kind, hash))
    }

    pub fn read(&self, kind: BlobKind, hash: BlobHash) -> Result<Vec<u8>, BlobError> {
        let path = self.path(kind, hash);
        let file = match asterune_platform::fs::read(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(BlobError::Missing(path));
            }
            Err(error) => return Err(BlobError::Io(path, error)),
        };
        let (found, bytes) =
            decode_file(&file).map_err(|what| BlobError::Corrupt(path.clone(), what))?;
        if found != kind {
            return Err(BlobError::Corrupt(path, "holds another kind of blob"));
        }
        Ok(bytes)
    }

    pub fn write(&self, kind: BlobKind, bytes: &[u8]) -> Result<BlobHash, BlobError> {
        let hash = BlobHash::of(bytes);
        self.write_hashed(kind, hash, bytes)?;
        Ok(hash)
    }

    pub fn write_hashed(
        &self,
        kind: BlobKind,
        hash: BlobHash,
        bytes: &[u8],
    ) -> Result<(), BlobError> {
        let path = self.path(kind, hash);
        if asterune_platform::fs::is_file(&path) {
            return Ok(());
        }
        let parent = path.parent().expect("a blob path has a directory");
        asterune_platform::fs::create_dir_all(parent)
            .map_err(|error| BlobError::Io(parent.to_path_buf(), error))?;
        asterune_fs::atomic::write(&path, &encode_file(kind, bytes))
            .map_err(|error| BlobError::Io(path.clone(), error))?;
        Ok(())
    }

    pub fn list(&self) -> Vec<(BlobKind, BlobHash, PathBuf)> {
        let mut found = Vec::new();
        let Ok(shards) = asterune_platform::fs::read_dir(&self.root) else {
            return found;
        };
        for shard in shards.flatten() {
            let Ok(files) = asterune_platform::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                let (Some(stem), Some(extension)) = (
                    path.file_stem().and_then(|s| s.to_str()),
                    path.extension().and_then(|s| s.to_str()),
                ) else {
                    continue;
                };
                if let (Some(kind), Some(hash)) =
                    (BlobKind::from_extension(extension), BlobHash::parse(stem))
                {
                    found.push((kind, hash, path));
                }
            }
        }
        found.sort();
        found
    }
}

fn project_cell() -> &'static RwLock<Option<Option<PathBuf>>> {
    static PROJECT: OnceLock<RwLock<Option<Option<PathBuf>>>> = OnceLock::new();
    PROJECT.get_or_init(|| RwLock::new(None))
}

pub fn set_project_dir(root: Option<PathBuf>) {
    if let Ok(mut cell) = project_cell().write() {
        *cell = Some(root);
    }
}

pub fn project_dir() -> Option<PathBuf> {
    if let Ok(cell) = project_cell().read()
        && let Some(root) = cell.as_ref()
    {
        return root.clone();
    }
    asterune_env::PROJECT_DIR
        .os()
        .map(PathBuf::from)
        .filter(|path| asterune_platform::fs::is_absolute(path))
}

pub fn cache_dir() -> Option<PathBuf> {
    project_dir().map(|root| root.join(CACHE_DIRECTORY))
}

pub fn project_store() -> Option<BlobStore> {
    project_dir().map(|root| BlobStore::of_project(&root))
}

static KNOWN: std::sync::Mutex<
    Option<std::collections::HashMap<usize, (std::sync::Weak<[u8]>, BlobHash)>>,
> = std::sync::Mutex::new(None);

fn address(bytes: &Arc<[u8]>) -> usize {
    Arc::as_ptr(bytes) as *const u8 as usize
}

pub fn remember_hash(bytes: &Arc<[u8]>, hash: BlobHash) {
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(Default::default);
    if known.len() > 4096 && known.len().is_power_of_two() {
        known.retain(|_, (weak, _)| weak.strong_count() > 0);
    }
    known.insert(address(bytes), (Arc::downgrade(bytes), hash));
}

pub fn hash_shared(bytes: &Arc<[u8]>) -> BlobHash {
    {
        let known = KNOWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((weak, hash)) = known.as_ref().and_then(|known| known.get(&address(bytes)))
            && weak
                .upgrade()
                .is_some_and(|alive| Arc::ptr_eq(&alive, bytes))
        {
            return *hash;
        }
    }
    let hash = BlobHash::of(bytes);
    remember_hash(bytes, hash);
    hash
}

pub fn background(job: impl FnOnce() + Send + 'static) {
    if !asterune_platform::HAS_THREADS {
        return job();
    }
    use std::sync::mpsc::{Sender, channel};
    type Job = Box<dyn FnOnce() + Send>;
    static WORKER: std::sync::Mutex<Option<Sender<Job>>> = std::sync::Mutex::new(None);
    let mut worker = WORKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let sender = worker.get_or_insert_with(|| {
        let (sender, receiver) = channel::<Job>();
        asterune_platform::thread::Builder::new()
            .name("asterune-cache-writer".into())
            .spawn(move || {
                for job in receiver {
                    job();
                    PENDING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                }
            })
            .expect("a cache writer thread");
        sender
    });
    PENDING.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    if let Err(failed) = sender.send(Box::new(job)) {
        PENDING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        (failed.0)();
    }
}

static PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn cache_owner_exists(cache: &Path) -> bool {
    cache
        .parent()
        .and_then(Path::parent)
        .is_some_and(asterune_platform::fs::is_dir)
}

pub fn write_meshes_in_background(project: &Path, parts: Vec<crate::instance::GeometryComponent>) {
    if parts.is_empty() {
        return;
    }
    let store = BlobStore::of_project(project);
    background(move || {
        for geometry in parts {
            let bytes = geometry.encoded_mesh();
            if bytes.is_empty() {
                continue;
            }
            let hash = hash_shared(&bytes);
            let _ = store.write_hashed(BlobKind::Mesh, hash, &bytes);
        }
    });
}

pub fn flush_background() {
    while PENDING.load(std::sync::atomic::Ordering::Acquire) > 0 {
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
    }
}

pub trait BlobSource: Send + Sync {
    fn blob(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError>;
}

impl BlobSource for BlobStore {
    fn blob(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError> {
        self.read(kind, hash).map(Arc::from)
    }
}

#[derive(Clone, Default)]
pub struct MemoryBlobs(pub std::collections::HashMap<(BlobKind, BlobHash), Arc<[u8]>>);

impl MemoryBlobs {
    pub fn insert(&mut self, kind: BlobKind, bytes: Arc<[u8]>) -> BlobHash {
        let hash = BlobHash::of(&bytes);
        self.0.insert((kind, hash), bytes);
        hash
    }
}

impl BlobSource for MemoryBlobs {
    fn blob(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError> {
        self.0.get(&(kind, hash)).cloned().ok_or_else(|| {
            BlobError::Missing(PathBuf::from(format!("{hash}.{}", kind.extension())))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_print_and_parse_back() {
        let hash = BlobHash::of(b"a mesh");
        let hex = hash.to_hex();
        assert_eq!(hex.len(), 32);
        assert_eq!(BlobHash::parse(&hex), Some(hash));
        assert_eq!(BlobHash::parse("XY"), None);
        assert_eq!(BlobHash::parse(&hex.to_uppercase()), None);
        let big = vec![7u8; 300 * 1024];
        assert_eq!(BlobHash::of(&big).0, blake3::hash(&big).as_bytes()[..16]);
    }

    #[test]
    fn blob_file_round_trips_and_is_written_once() {
        let root = asterune_testkit::scratch_path("blob-store");
        let store = BlobStore::of_project(&root);
        let hash = store.write(BlobKind::Mesh, b"vertices").unwrap();
        let path = store.path(BlobKind::Mesh, hash);
        assert!(path.starts_with(root.join("blobs").join(&hash.to_hex()[..2])));
        assert_eq!(store.read(BlobKind::Mesh, hash).unwrap(), b"vertices");
        let stamp = asterune_platform::fs::metadata(&path)
            .unwrap()
            .modified()
            .unwrap();
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(10));
        store.write(BlobKind::Mesh, b"vertices").unwrap();
        assert_eq!(
            asterune_platform::fs::metadata(&path)
                .unwrap()
                .modified()
                .unwrap(),
            stamp,
            "immutable"
        );
        assert!(matches!(
            store.read(BlobKind::Csg, hash),
            Err(BlobError::Missing(_))
        ));
        assert_eq!(store.list(), vec![(BlobKind::Mesh, hash, path.clone())]);
        let mut corrupt = asterune_platform::fs::read(&path).unwrap();
        corrupt.truncate(corrupt.len() - 2);
        asterune_platform::fs::write(&path, corrupt).unwrap();
        assert!(matches!(
            store.read(BlobKind::Mesh, hash),
            Err(BlobError::Corrupt(..))
        ));
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
