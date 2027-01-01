use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const READ_LIMIT: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileRoot {
    Saves,
    Cache,
    Game,
    Temp,
    Home,
    Documents,
    Desktop,
    Downloads,
}

impl FileRoot {
    pub const ALL: [Self; 8] = [
        Self::Saves,
        Self::Cache,
        Self::Game,
        Self::Temp,
        Self::Home,
        Self::Documents,
        Self::Desktop,
        Self::Downloads,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Saves => "Saves",
            Self::Cache => "Cache",
            Self::Game => "Game",
            Self::Temp => "Temp",
            Self::Home => "Home",
            Self::Documents => "Documents",
            Self::Desktop => "Desktop",
            Self::Downloads => "Downloads",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|root| root.name() == name)
    }

    pub fn writable(self) -> bool {
        self != Self::Game
    }

    pub fn has_quota(self) -> bool {
        matches!(self, Self::Saves | Self::Cache)
    }

    pub fn capability(self) -> Option<crate::capabilities::Capability> {
        use crate::capabilities::Capability;
        match self {
            Self::Saves | Self::Cache | Self::Temp => Some(Capability::Saves),
            Self::Game => None,
            Self::Home | Self::Documents | Self::Desktop | Self::Downloads => {
                Some(Capability::RawFiles)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FileLocation {
    In(FileRoot, String),
    Path(PathBuf),
}

impl FileLocation {
    pub fn in_root(root: FileRoot, path: &str) -> Result<Self, String> {
        Ok(Self::In(root, clean_relative(path)?))
    }

    pub fn absolute(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        if !asterune_platform::fs::is_absolute(&path) {
            return Err(format!(
                "{} is not an absolute path (use a root, like Files.Saves, for relative ones)",
                path.display()
            ));
        }
        Ok(Self::Path(asterune_fs::path::simplified(path)))
    }

    pub fn root(&self) -> Option<FileRoot> {
        match self {
            Self::In(root, _) => Some(*root),
            Self::Path(_) => None,
        }
    }

    pub fn join(&self, name: &str) -> Result<Self, String> {
        match self {
            Self::In(root, path) if path.is_empty() => Self::in_root(*root, name),
            Self::In(root, path) => Self::in_root(*root, &format!("{path}/{name}")),
            Self::Path(path) => Ok(Self::Path(path.join(clean_relative(name)?))),
        }
    }

    pub fn display(&self) -> String {
        match self {
            Self::In(root, path) if path.is_empty() => root.name().to_owned(),
            Self::In(root, path) => format!("{}/{path}", root.name()),
            Self::Path(path) => path.display().to_string(),
        }
    }

    fn name(&self) -> String {
        match self {
            Self::In(root, path) => path
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(root.name())
                .to_owned(),
            Self::Path(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        }
    }
}

pub fn clean_relative(path: &str) -> Result<String, String> {
    if path.contains('\0') {
        return Err("a path cannot contain a NUL character".into());
    }
    if path.contains('\\') {
        return Err(format!("{path}: paths are '/'-separated"));
    }
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic();
    if path.starts_with('/') || drive {
        return Err(format!(
            "{path} is absolute: a root takes paths relative to it (Files:Read takes absolute ones)"
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(format!("{path} leaves its root"));
                }
            }
            part => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileInfo {
    pub name: String,
    pub path: String,
    pub is_folder: bool,
    pub size: u64,
    pub modified: Option<f64>,
    pub created: Option<f64>,
    pub read_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Read,
    Write,
    Append,
    ReadWrite,
}

impl OpenMode {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "r" | "Read" => Self::Read,
            "w" | "Write" => Self::Write,
            "a" | "Append" => Self::Append,
            "r+" | "rw" | "ReadWrite" => Self::ReadWrite,
            _ => return None,
        })
    }

    pub fn writes(self) -> bool {
        self != Self::Read
    }
}

pub trait OpenFile: Send {
    fn read(&mut self, count: usize) -> Result<Vec<u8>, String>;
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
    fn seek(&mut self, position: SeekFrom) -> Result<u64, String>;
    fn size(&mut self) -> Result<u64, String>;
    fn flush(&mut self) -> Result<(), String>;
}

pub type FileAnswer<T> = Result<T, String>;

pub trait FileProvider: Send + Sync {
    fn root_path(&self, root: FileRoot) -> Option<PathBuf>;
    fn read(&self, at: &FileLocation, limit: u64) -> FileAnswer<Vec<u8>>;
    fn write(&self, at: &FileLocation, bytes: &[u8], append: bool) -> FileAnswer<()>;
    fn info(&self, at: &FileLocation) -> FileAnswer<Option<FileInfo>>;
    fn list(&self, at: &FileLocation) -> FileAnswer<Vec<FileInfo>>;
    fn make_folder(&self, at: &FileLocation) -> FileAnswer<()>;
    fn remove(&self, at: &FileLocation, recursive: bool) -> FileAnswer<bool>;
    fn rename(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()>;
    fn copy(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()>;
    fn open(&self, at: &FileLocation, mode: OpenMode) -> FileAnswer<Box<dyn OpenFile>>;
    fn usage(&self, root: FileRoot) -> u64;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

const NO_FILES: &str = "CapabilityUnavailable: Files is not available (no provider registered)";

impl FileProvider for NoFiles {
    fn root_path(&self, _: FileRoot) -> Option<PathBuf> {
        None
    }
    fn read(&self, _: &FileLocation, _: u64) -> FileAnswer<Vec<u8>> {
        Err(NO_FILES.into())
    }
    fn write(&self, _: &FileLocation, _: &[u8], _: bool) -> FileAnswer<()> {
        Err(NO_FILES.into())
    }
    fn info(&self, _: &FileLocation) -> FileAnswer<Option<FileInfo>> {
        Err(NO_FILES.into())
    }
    fn list(&self, _: &FileLocation) -> FileAnswer<Vec<FileInfo>> {
        Err(NO_FILES.into())
    }
    fn make_folder(&self, _: &FileLocation) -> FileAnswer<()> {
        Err(NO_FILES.into())
    }
    fn remove(&self, _: &FileLocation, _: bool) -> FileAnswer<bool> {
        Err(NO_FILES.into())
    }
    fn rename(&self, _: &FileLocation, _: &FileLocation) -> FileAnswer<()> {
        Err(NO_FILES.into())
    }
    fn copy(&self, _: &FileLocation, _: &FileLocation) -> FileAnswer<()> {
        Err(NO_FILES.into())
    }
    fn open(&self, _: &FileLocation, _: OpenMode) -> FileAnswer<Box<dyn OpenFile>> {
        Err(NO_FILES.into())
    }
    fn usage(&self, _: FileRoot) -> u64 {
        0
    }
}

fn io_error(at: &FileLocation, error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => format!("{}: no such file or folder", at.display()),
        std::io::ErrorKind::PermissionDenied => format!("{}: permission denied", at.display()),
        _ => format!("{}: {error}", at.display()),
    }
}

fn unix_seconds(time: std::io::Result<asterune_platform::time::SystemTime>) -> Option<f64> {
    time.ok()?
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs_f64())
}

#[derive(Debug)]
pub struct LocalFiles {
    roots: BTreeMap<FileRoot, PathBuf>,
    usage: Mutex<BTreeMap<FileRoot, u64>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameFolders {
    pub config: PathBuf,
    pub saves: PathBuf,
    pub cache: PathBuf,
}

static GAME_FOLDERS: std::sync::OnceLock<GameFolders> = std::sync::OnceLock::new();

pub fn game_folders() -> Option<&'static GameFolders> {
    GAME_FOLDERS.get()
}

impl LocalFiles {
    pub fn new(app_dir: &Path) -> Self {
        let files = Self::rooted(app_dir);
        if let (Some(saves), Some(cache)) = (
            files.roots.get(&FileRoot::Saves),
            files.roots.get(&FileRoot::Cache),
        ) {
            let _ = GAME_FOLDERS.set(GameFolders {
                config: app_dir.to_path_buf(),
                saves: saves.clone(),
                cache: cache.clone(),
            });
        }
        files
    }

    fn rooted(app_dir: &Path) -> Self {
        let mut roots = BTreeMap::new();
        roots.insert(FileRoot::Saves, app_dir.join("saves"));
        roots.insert(
            FileRoot::Cache,
            cache_directory(app_dir).unwrap_or_else(|| app_dir.join("cache")),
        );
        let temp = asterune_platform::fs::temp_dir().join(format!(
            "asterune-{}-{}",
            app_dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            asterune_platform::process_id()
        ));
        roots.insert(FileRoot::Temp, temp);
        for root in [
            FileRoot::Home,
            FileRoot::Documents,
            FileRoot::Desktop,
            FileRoot::Downloads,
        ] {
            if let Some(path) = user_directory(root) {
                roots.insert(root, path);
            }
        }
        Self {
            roots,
            usage: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn under(base: &Path) -> Self {
        let roots = FileRoot::ALL
            .into_iter()
            .filter(|root| *root != FileRoot::Game)
            .map(|root| (root, base.join(root.name())))
            .collect();
        Self {
            roots,
            usage: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn with_root(mut self, root: FileRoot, path: PathBuf) -> Self {
        self.roots.insert(root, path);
        self
    }

    /// Where `at` is on disk. A path in a root must stay in it once its
    /// symlinks are followed.
    fn resolve(&self, at: &FileLocation) -> FileAnswer<PathBuf> {
        match at {
            FileLocation::Path(path) => Ok(path.clone()),
            FileLocation::In(root, relative) => {
                let base = self.base(*root)?;
                let full = if relative.is_empty() {
                    base.clone()
                } else {
                    base.join(relative)
                };
                if let Ok(real_base) = asterune_platform::fs::canonicalize(&base) {
                    let mut existing = full.as_path();
                    let real = loop {
                        match asterune_platform::fs::canonicalize(existing) {
                            Ok(real) => break Some(real),
                            Err(_) => match existing.parent() {
                                Some(parent) if parent.starts_with(&base) => existing = parent,
                                _ => break None,
                            },
                        }
                    };
                    if let Some(real) = real
                        && !real.starts_with(&real_base)
                    {
                        return Err(format!(
                            "{}: a link leads out of {}",
                            at.display(),
                            root.name()
                        ));
                    }
                }
                Ok(full)
            }
        }
    }

    fn base(&self, root: FileRoot) -> FileAnswer<PathBuf> {
        if root == FileRoot::Game {
            return crate::assets::project_root()
                .ok_or_else(|| "Game: this game has no packaged files on disk".to_owned());
        }
        self.roots
            .get(&root)
            .cloned()
            .ok_or_else(|| format!("{}: this system has no such folder", root.name()))
    }

    fn info_of(&self, at: &FileLocation, path: &Path) -> FileAnswer<Option<FileInfo>> {
        match asterune_platform::fs::metadata(path) {
            Ok(metadata) => Ok(Some(FileInfo {
                name: at.name(),
                path: at.display(),
                is_folder: metadata.is_dir(),
                size: if metadata.is_dir() { 0 } else { metadata.len() },
                modified: unix_seconds(metadata.modified()),
                created: unix_seconds(metadata.created()),
                read_only: metadata.permissions().readonly()
                    || at.root().is_some_and(|root| !root.writable()),
            })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(at, error)),
        }
    }

    fn adjust_usage(&self, root: Option<FileRoot>, before: u64, after: u64) {
        let Some(root) = root.filter(|root| root.has_quota()) else {
            return;
        };
        let mut usage = self
            .usage
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(total) = usage.get_mut(&root) {
            *total = total.saturating_sub(before).saturating_add(after);
        }
    }

    fn forget_usage(&self, root: Option<FileRoot>) {
        if let Some(root) = root {
            self.usage
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&root);
        }
    }

    fn size_of(path: &Path) -> u64 {
        asterune_platform::fs::metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map_or(0, |metadata| metadata.len())
    }

    fn game_volume() -> Option<crate::assets::ShippedAssets> {
        crate::assets::shipped()
    }
}

fn folder_size(path: &Path) -> u64 {
    let Ok(entries) = asterune_platform::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |metadata| metadata.len()),
            _ => 0,
        })
        .sum()
}

impl FileProvider for LocalFiles {
    fn root_path(&self, root: FileRoot) -> Option<PathBuf> {
        self.base(root).ok()
    }

    fn read(&self, at: &FileLocation, limit: u64) -> FileAnswer<Vec<u8>> {
        if let FileLocation::In(FileRoot::Game, relative) = at
            && let Some(volume) = Self::game_volume()
        {
            return volume
                .read_file(relative, limit)
                .map_err(|error| format!("{}: {error}", at.display()));
        }
        let path = self.resolve(at)?;
        let file = asterune_platform::fs::File::open(&path).map_err(|error| io_error(at, error))?;
        let size = file.metadata().map_err(|error| io_error(at, error))?;
        if size.is_dir() {
            return Err(format!("{} is a folder", at.display()));
        }
        if size.len() > limit {
            return Err(format!(
                "{} is {} bytes, more than one read takes ({limit}): read it through Files:Open",
                at.display(),
                size.len()
            ));
        }
        let mut bytes = Vec::with_capacity(size.len() as usize);
        file.take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(at, error))?;
        Ok(bytes)
    }

    fn write(&self, at: &FileLocation, bytes: &[u8], append: bool) -> FileAnswer<()> {
        let path = self.resolve(at)?;
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| io_error(at, error))?;
        }
        let before = Self::size_of(&path);
        if append {
            let mut file = asterune_platform::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|error| io_error(at, error))?;
            file.write_all(bytes).map_err(|error| io_error(at, error))?;
            self.adjust_usage(at.root(), 0, bytes.len() as u64);
        } else {
            asterune_fs::atomic::write(&path, bytes).map_err(|error| io_error(at, error))?;
            self.adjust_usage(at.root(), before, bytes.len() as u64);
        }
        Ok(())
    }

    fn info(&self, at: &FileLocation) -> FileAnswer<Option<FileInfo>> {
        if let FileLocation::In(FileRoot::Game, relative) = at
            && let Some(volume) = Self::game_volume()
        {
            return Ok(volume.info(relative).map(|(is_folder, size)| FileInfo {
                name: at.name(),
                path: at.display(),
                is_folder,
                size,
                modified: None,
                created: None,
                read_only: true,
            }));
        }
        let path = self.resolve(at)?;
        self.info_of(at, &path)
    }

    fn list(&self, at: &FileLocation) -> FileAnswer<Vec<FileInfo>> {
        if let FileLocation::In(FileRoot::Game, relative) = at
            && let Some(volume) = Self::game_volume()
        {
            let mut listed = Vec::new();
            for (name, is_folder, size) in volume.list_folder(relative) {
                let location = at.join(&name)?;
                listed.push(FileInfo {
                    name,
                    path: location.display(),
                    is_folder,
                    size,
                    modified: None,
                    created: None,
                    read_only: true,
                });
            }
            return Ok(listed);
        }
        let path = self.resolve(at)?;
        let entries = match asterune_platform::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && matches!(at, FileLocation::In(_, relative) if relative.is_empty()) =>
            {
                return Ok(Vec::new());
            }
            Err(error) => return Err(io_error(at, error)),
        };
        let mut listed = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let location = match at {
                FileLocation::Path(folder) => FileLocation::Path(folder.join(&name)),
                _ => at.join(&name)?,
            };
            if let Some(info) = self.info_of(&location, &entry.path())? {
                listed.push(info);
            }
        }
        listed.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(listed)
    }

    fn make_folder(&self, at: &FileLocation) -> FileAnswer<()> {
        let path = self.resolve(at)?;
        asterune_platform::fs::create_dir_all(path).map_err(|error| io_error(at, error))
    }

    fn remove(&self, at: &FileLocation, recursive: bool) -> FileAnswer<bool> {
        let path = self.resolve(at)?;
        if matches!(at, FileLocation::In(_, relative) if relative.is_empty()) {
            return Err(format!("{}: a root itself cannot be removed", at.display()));
        }
        let metadata = match asterune_platform::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(io_error(at, error)),
        };
        if metadata.is_dir() {
            let removed = if recursive {
                asterune_platform::fs::remove_dir_all(&path)
            } else {
                asterune_platform::fs::remove_dir(&path)
            };
            removed.map_err(|error| match error.kind() {
                std::io::ErrorKind::DirectoryNotEmpty => format!(
                    "{} is a folder that is not empty: pass true to remove what it holds",
                    at.display()
                ),
                _ => io_error(at, error),
            })?;
            self.forget_usage(at.root());
        } else {
            asterune_platform::fs::remove_file(&path).map_err(|error| io_error(at, error))?;
            self.adjust_usage(at.root(), metadata.len(), 0);
        }
        Ok(true)
    }

    fn rename(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()> {
        let source = self.resolve(from)?;
        let target = self.resolve(to)?;
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| io_error(to, error))?;
        }
        asterune_platform::fs::rename(&source, &target).map_err(|error| io_error(from, error))?;
        self.forget_usage(from.root());
        self.forget_usage(to.root());
        Ok(())
    }

    fn copy(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()> {
        let target = self.resolve(to)?;
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| io_error(to, error))?;
        }
        let before = Self::size_of(&target);
        if let FileLocation::In(FileRoot::Game, _) = from
            && Self::game_volume().is_some()
        {
            let bytes = self.read(from, u64::MAX)?;
            asterune_fs::atomic::write(&target, &bytes).map_err(|error| io_error(to, error))?;
            self.adjust_usage(to.root(), before, bytes.len() as u64);
            return Ok(());
        }
        let source = self.resolve(from)?;
        if asterune_platform::fs::is_dir(&source) {
            return Err(format!(
                "{} is a folder: copy its files one by one",
                from.display()
            ));
        }
        asterune_fs::atomic::copy(&target, &source).map_err(|error| io_error(from, error))?;
        self.adjust_usage(to.root(), before, Self::size_of(&target));
        Ok(())
    }

    fn open(&self, at: &FileLocation, mode: OpenMode) -> FileAnswer<Box<dyn OpenFile>> {
        if let FileLocation::In(FileRoot::Game, _) = at
            && Self::game_volume().is_some()
        {
            let bytes = self.read(at, u64::MAX)?;
            return Ok(Box::new(MemoryHandle::reading(bytes)));
        }
        let path = self.resolve(at)?;
        if mode.writes()
            && let Some(parent) = path.parent()
        {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| io_error(at, error))?;
        }
        let mut options = asterune_platform::fs::OpenOptions::new();
        match mode {
            OpenMode::Read => options.read(true),
            OpenMode::Write => options.write(true).create(true).truncate(true),
            OpenMode::Append => options.append(true).create(true),
            OpenMode::ReadWrite => options.read(true).write(true).create(true),
        };
        let file = options.open(&path).map_err(|error| io_error(at, error))?;
        if mode.writes() {
            self.forget_usage(at.root());
        }
        Ok(Box::new(DiskHandle {
            file,
            name: at.display(),
        }))
    }

    fn usage(&self, root: FileRoot) -> u64 {
        if let Some(total) = self
            .usage
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&root)
        {
            return *total;
        }
        let total = self.base(root).map_or(0, |base| folder_size(&base));
        if root.has_quota() {
            self.usage
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(root, total);
        }
        total
    }
}

struct DiskHandle {
    file: asterune_platform::fs::File,
    name: String,
}

impl OpenFile for DiskHandle {
    fn read(&mut self, count: usize) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::with_capacity(count.min(1 << 20));
        (&mut self.file)
            .take(count as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{}: {error}", self.name))?;
        Ok(bytes)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.file
            .write_all(bytes)
            .map_err(|error| format!("{}: {error}", self.name))
    }

    fn seek(&mut self, position: SeekFrom) -> Result<u64, String> {
        self.file
            .seek(position)
            .map_err(|error| format!("{}: {error}", self.name))
    }

    fn size(&mut self) -> Result<u64, String> {
        self.file
            .metadata()
            .map(|metadata| metadata.len())
            .map_err(|error| format!("{}: {error}", self.name))
    }

    fn flush(&mut self) -> Result<(), String> {
        self.file
            .flush()
            .map_err(|error| format!("{}: {error}", self.name))
    }
}

fn cache_directory(app_dir: &Path) -> Option<PathBuf> {
    let name = app_dir.file_name()?;
    let base = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library")
            .join("Caches")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?
    };
    Some(base.join(name))
}

fn home_directory() -> Option<PathBuf> {
    let home = if cfg!(target_os = "windows") {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    };
    home.map(PathBuf::from).filter(|path| path.is_absolute())
}

fn user_directory(root: FileRoot) -> Option<PathBuf> {
    let home = home_directory()?;
    let (xdg, fallback) = match root {
        FileRoot::Home => return Some(home),
        FileRoot::Documents => ("XDG_DOCUMENTS_DIR", "Documents"),
        FileRoot::Desktop => ("XDG_DESKTOP_DIR", "Desktop"),
        FileRoot::Downloads => ("XDG_DOWNLOAD_DIR", "Downloads"),
        _ => return None,
    };
    if cfg!(all(unix, not(target_os = "macos"))) {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        if let Ok(text) = asterune_platform::fs::read_to_string(config.join("user-dirs.dirs"))
            && let Some(path) = parse_user_dirs(&text, xdg, &home)
        {
            return Some(path);
        }
    }
    Some(home.join(fallback))
}

fn parse_user_dirs(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let value = line
            .trim()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix('=')?;
        let value = value.trim().trim_matches('"');
        let path = match value.strip_prefix("$HOME") {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(value),
        };
        path.is_absolute().then_some(path)
    })
}

#[derive(Clone, Debug, Default)]
pub struct MemoryFiles {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    folders: Arc<Mutex<std::collections::BTreeSet<String>>>,
}

fn memory_key(at: &FileLocation) -> String {
    match at {
        FileLocation::In(root, path) if path.is_empty() => root.name().to_owned(),
        FileLocation::In(root, path) => format!("{}/{path}", root.name()),
        FileLocation::Path(path) => {
            format!("/{}", path.display().to_string().trim_start_matches('/'))
        }
    }
}

impl MemoryFiles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(self, key: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.locked().insert(key.to_owned(), bytes.into());
        self
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.locked().get(key).cloned()
    }

    pub fn keys(&self) -> Vec<String> {
        self.locked().keys().cloned().collect()
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
        self.files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn folders(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeSet<String>> {
        self.folders
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_folder(&self, key: &str) -> bool {
        let prefix = format!("{key}/");
        !key.contains('/')
            || self.folders().contains(key)
            || self.locked().keys().any(|file| file.starts_with(&prefix))
    }

    fn info_at(&self, at: &FileLocation, key: &str) -> Option<FileInfo> {
        let file = self.locked().get(key).map(Vec::len);
        let is_folder = file.is_none() && self.is_folder(key);
        (file.is_some() || is_folder).then(|| FileInfo {
            name: at.name(),
            path: at.display(),
            is_folder,
            size: file.unwrap_or(0) as u64,
            modified: None,
            created: None,
            read_only: at.root().is_some_and(|root| !root.writable()),
        })
    }
}

impl FileProvider for MemoryFiles {
    fn root_path(&self, _: FileRoot) -> Option<PathBuf> {
        None
    }

    fn read(&self, at: &FileLocation, limit: u64) -> FileAnswer<Vec<u8>> {
        let bytes = self
            .locked()
            .get(&memory_key(at))
            .cloned()
            .ok_or_else(|| format!("{}: no such file or folder", at.display()))?;
        if bytes.len() as u64 > limit {
            return Err(format!(
                "{} is {} bytes, more than one read takes ({limit}): read it through Files:Open",
                at.display(),
                bytes.len()
            ));
        }
        Ok(bytes)
    }

    fn write(&self, at: &FileLocation, bytes: &[u8], append: bool) -> FileAnswer<()> {
        let key = memory_key(at);
        if self.folders().contains(&key) {
            return Err(format!("{} is a folder", at.display()));
        }
        let mut files = self.locked();
        let file = files.entry(key).or_default();
        if !append {
            file.clear();
        }
        file.extend_from_slice(bytes);
        Ok(())
    }

    fn info(&self, at: &FileLocation) -> FileAnswer<Option<FileInfo>> {
        Ok(self.info_at(at, &memory_key(at)))
    }

    fn list(&self, at: &FileLocation) -> FileAnswer<Vec<FileInfo>> {
        let key = memory_key(at);
        if self.locked().contains_key(&key) {
            return Err(format!("{} is a file", at.display()));
        }
        let prefix = format!("{key}/");
        let mut names = std::collections::BTreeSet::new();
        for path in self.locked().keys().chain(self.folders().iter()) {
            if let Some(rest) = path.strip_prefix(&prefix) {
                names.insert(rest.split('/').next().unwrap_or(rest).to_owned());
            }
        }
        let mut listed = Vec::new();
        for name in names {
            let location = match at {
                FileLocation::Path(folder) => FileLocation::Path(folder.join(&name)),
                _ => at.join(&name)?,
            };
            if let Some(info) = self.info_at(&location, &format!("{prefix}{name}")) {
                listed.push(info);
            }
        }
        Ok(listed)
    }

    fn make_folder(&self, at: &FileLocation) -> FileAnswer<()> {
        self.folders().insert(memory_key(at));
        Ok(())
    }

    fn remove(&self, at: &FileLocation, recursive: bool) -> FileAnswer<bool> {
        let key = memory_key(at);
        if self.locked().remove(&key).is_some() {
            return Ok(true);
        }
        let prefix = format!("{key}/");
        let held: Vec<String> = self
            .locked()
            .keys()
            .filter(|file| file.starts_with(&prefix))
            .cloned()
            .collect();
        if !held.is_empty() && !recursive {
            return Err(format!(
                "{} is a folder that is not empty: pass true to remove what it holds",
                at.display()
            ));
        }
        let mut files = self.locked();
        for file in &held {
            files.remove(file);
        }
        drop(files);
        let mut folders = self.folders();
        let had_folder = folders.remove(&key);
        folders.retain(|folder| !folder.starts_with(&prefix));
        Ok(had_folder || !held.is_empty())
    }

    fn rename(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()> {
        let bytes = self
            .locked()
            .remove(&memory_key(from))
            .ok_or_else(|| format!("{}: no such file or folder", from.display()))?;
        self.locked().insert(memory_key(to), bytes);
        Ok(())
    }

    fn copy(&self, from: &FileLocation, to: &FileLocation) -> FileAnswer<()> {
        let bytes = self.read(from, u64::MAX)?;
        self.locked().insert(memory_key(to), bytes);
        Ok(())
    }

    fn open(&self, at: &FileLocation, mode: OpenMode) -> FileAnswer<Box<dyn OpenFile>> {
        let key = memory_key(at);
        let existing = self.locked().get(&key).cloned();
        let bytes = match (mode, existing) {
            (OpenMode::Read, None) => {
                return Err(format!("{}: no such file or folder", at.display()));
            }
            (OpenMode::Write, _) => Vec::new(),
            (_, existing) => existing.unwrap_or_default(),
        };
        let position = if mode == OpenMode::Append {
            bytes.len() as u64
        } else {
            0
        };
        Ok(Box::new(MemoryHandle {
            bytes: std::io::Cursor::new(bytes),
            store: mode.writes().then(|| (self.clone(), key)),
            start: position,
        }))
    }

    fn usage(&self, root: FileRoot) -> u64 {
        let prefix = format!("{}/", root.name());
        self.locked()
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, bytes)| bytes.len() as u64)
            .sum()
    }
}

struct MemoryHandle {
    bytes: std::io::Cursor<Vec<u8>>,
    store: Option<(MemoryFiles, String)>,
    start: u64,
}

impl MemoryHandle {
    fn reading(bytes: Vec<u8>) -> Self {
        Self {
            bytes: std::io::Cursor::new(bytes),
            store: None,
            start: 0,
        }
    }
}

impl OpenFile for MemoryHandle {
    fn read(&mut self, count: usize) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        (&mut self.bytes)
            .take(count as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.store.is_none() {
            return Err("the file was opened for reading".into());
        }
        if self.start > 0 {
            self.bytes
                .set_position(self.start.max(self.bytes.position()));
            self.start = 0;
        }
        self.bytes
            .write_all(bytes)
            .map_err(|error| error.to_string())
    }

    fn seek(&mut self, position: SeekFrom) -> Result<u64, String> {
        self.start = 0;
        self.bytes.seek(position).map_err(|error| error.to_string())
    }

    fn size(&mut self) -> Result<u64, String> {
        Ok(self.bytes.get_ref().len() as u64)
    }

    fn flush(&mut self) -> Result<(), String> {
        if let Some((files, key)) = &self.store {
            files
                .locked()
                .insert(key.clone(), self.bytes.get_ref().clone());
        }
        Ok(())
    }
}

impl Drop for MemoryHandle {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_local_files_are_game_folders() {
        let base = tempfile::tempdir().unwrap();
        let app = base.path().join("com.example.game");
        let files = LocalFiles::new(&app);
        let folders = game_folders().expect("made with LocalFiles::new");
        assert_eq!(folders.config, app);
        assert_eq!(folders.saves, app.join("saves"));
        assert_eq!(
            Some(folders.saves.clone()),
            files.root_path(FileRoot::Saves)
        );
        assert_eq!(
            Some(folders.cache.clone()),
            files.root_path(FileRoot::Cache)
        );
        let _second = LocalFiles::new(&base.path().join("other"));
        assert_eq!(
            game_folders().unwrap().config,
            app,
            "the first is the game's"
        );
    }

    #[test]
    fn relative_path_normalizes_internal_parent_segments() {
        assert_eq!(clean_relative("a/./b/../c.txt").unwrap(), "a/c.txt");
        assert_eq!(clean_relative("").unwrap(), "");
        assert!(clean_relative("../x").is_err());
        assert!(clean_relative("a/../../x").is_err());
        assert!(clean_relative("/etc/passwd").is_err());
        assert!(clean_relative("C:/Windows").is_err());
        assert!(clean_relative("a\\b").is_err());
    }

    #[test]
    fn user_dirs_line_expands_home() {
        let text =
            "# comment\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\nXDG_DOWNLOAD_DIR=\"/data/dl\"\n";
        let home = Path::new("/home/a");
        assert_eq!(
            parse_user_dirs(text, "XDG_DOCUMENTS_DIR", home),
            Some(PathBuf::from("/home/a/Dokumente"))
        );
        assert_eq!(
            parse_user_dirs(text, "XDG_DOWNLOAD_DIR", home),
            Some(PathBuf::from("/data/dl"))
        );
        assert_eq!(parse_user_dirs(text, "XDG_DESKTOP_DIR", home), None);
    }

    #[cfg(unix)]
    #[test]
    fn root_escape_via_symlink_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        asterune_platform::fs::create_dir_all(&outside).unwrap();
        asterune_platform::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        let files = LocalFiles::under(&dir.path().join("game"));
        let saves = dir.path().join("game").join("Saves");
        asterune_platform::fs::create_dir_all(&saves).unwrap();
        std::os::unix::fs::symlink(&outside, saves.join("link")).unwrap();
        let at = FileLocation::in_root(FileRoot::Saves, "link/secret.txt").unwrap();
        let error = files.read(&at, READ_LIMIT).unwrap_err();
        assert!(error.contains("a link leads out of Saves"), "{error}");
        let error = files.write(&at, b"x", false).unwrap_err();
        assert!(error.contains("a link leads out of Saves"), "{error}");
        assert_eq!(
            asterune_platform::fs::read(outside.join("secret.txt")).unwrap(),
            b"secret"
        );
    }

    #[test]
    fn local_files_write_list_remove() {
        let dir = tempfile::tempdir().unwrap();
        let files = LocalFiles::under(dir.path());
        let slot = FileLocation::in_root(FileRoot::Saves, "slots/1.json").unwrap();
        files.write(&slot, b"{}", false).unwrap();
        files.write(&slot, b"[]", true).unwrap();
        assert_eq!(files.read(&slot, READ_LIMIT).unwrap(), b"{}[]");
        let folder = FileLocation::in_root(FileRoot::Saves, "slots").unwrap();
        let listed = files.list(&folder).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "1.json");
        assert_eq!(listed[0].path, "Saves/slots/1.json");
        assert_eq!(listed[0].size, 4);
        assert_eq!(files.usage(FileRoot::Saves), 4);
        assert!(files.remove(&folder, false).is_err());
        assert!(files.remove(&folder, true).unwrap());
        assert_eq!(files.info(&slot).unwrap(), None);
        assert_eq!(files.usage(FileRoot::Saves), 0);
    }

    #[test]
    fn local_files_read_over_limit_refused() {
        let dir = tempfile::tempdir().unwrap();
        let files = LocalFiles::under(dir.path());
        let at = FileLocation::in_root(FileRoot::Cache, "big.bin").unwrap();
        files.write(&at, &[0; 64], false).unwrap();
        assert!(files.read(&at, 63).unwrap_err().contains("Files:Open"));
        assert_eq!(files.read(&at, 64).unwrap().len(), 64);
    }

    #[test]
    fn memory_handle_appends_and_seeks() {
        let files = MemoryFiles::new().with("Saves/log.txt", "ab");
        let at = FileLocation::in_root(FileRoot::Saves, "log.txt").unwrap();
        let mut handle = files.open(&at, OpenMode::Append).unwrap();
        handle.write(b"cd").unwrap();
        drop(handle);
        assert_eq!(files.get("Saves/log.txt").unwrap(), b"abcd");
        let mut handle = files.open(&at, OpenMode::Read).unwrap();
        handle.seek(SeekFrom::Start(1)).unwrap();
        assert_eq!(handle.read(2).unwrap(), b"bc");
        assert!(handle.write(b"x").is_err());
    }

    #[test]
    fn memory_files_list_nested_names_once() {
        let files = MemoryFiles::new()
            .with("Saves/a/1.txt", "1")
            .with("Saves/a/2.txt", "22")
            .with("Saves/b.txt", "b");
        let root = FileLocation::in_root(FileRoot::Saves, "").unwrap();
        let listed = files.list(&root).unwrap();
        let names: Vec<_> = listed
            .iter()
            .map(|info| (info.name.as_str(), info.is_folder))
            .collect();
        assert_eq!(names, [("a", true), ("b.txt", false)]);
        assert_eq!(files.usage(FileRoot::Saves), 4);
    }
}
