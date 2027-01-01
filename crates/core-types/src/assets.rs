use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use crate::enums::MATERIALS;

pub const ASSETS_DIRECTORY: &str = "assets";
pub const META_SUFFIX: &str = ".meta.json";
pub const SCHEME: &str = "asset://";
pub const MATERIAL_FILE: &str = "material.json";

pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_FOLDER_DEPTH: usize = 9;
pub const MAX_REFERENCE_BYTES: usize = 512;
pub const MAX_SCAN_ENTRIES: usize = 20_000;
pub const MAX_WALK_ENTRIES: usize = 200_000;
pub const MAX_IMAGE_EDGE: u32 = 4096;
pub const MAX_DECODE_PIXELS: u64 = 16384 * 16384;
pub const MAX_AUDIO_SECONDS: f64 = 20.0 * 60.0;
pub const MAX_MATERIALS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetKind {
    Image,
    Audio,
    Material,
    LightProfile,
    ColorGrade,
    Font,
    Video,
    BakedLighting,
    TextureGraph,
    Bake,
    VolumeTexture,
}

impl AssetKind {
    pub const ALL: [Self; 11] = [
        Self::Image,
        Self::Audio,
        Self::Material,
        Self::LightProfile,
        Self::ColorGrade,
        Self::Font,
        Self::Video,
        Self::BakedLighting,
        Self::TextureGraph,
        Self::Bake,
        Self::VolumeTexture,
    ];

    pub fn directory(self) -> &'static str {
        match self {
            Self::Image => "Images",
            Self::Audio => "Audio",
            Self::Material => "Materials",
            Self::LightProfile | Self::ColorGrade => "Lighting",
            Self::Font => "Fonts",
            Self::Video => "Videos",
            Self::BakedLighting => "BakedLighting",
            Self::TextureGraph => "TextureGraphs",
            Self::Bake => "Bakes",
            Self::VolumeTexture => "Volumes",
        }
    }

    pub fn from_directory(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.directory().eq_ignore_ascii_case(name))
    }

    pub fn of_name(name: &str) -> Self {
        name.rsplit_once('.')
            .and_then(|(_, extension)| Self::for_extension(extension))
            .unwrap_or(Self::Material)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Audio => "Audio",
            Self::Material => "Material",
            Self::LightProfile => "Light profile",
            Self::ColorGrade => "Color grade",
            Self::Font => "Font",
            Self::Video => "Video",
            Self::BakedLighting => "Baked lighting",
            Self::TextureGraph => "Texture graph",
            Self::Bake => "Bake",
            Self::VolumeTexture => "3D texture",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Material => "material",
            Self::LightProfile => "lightProfile",
            Self::ColorGrade => "colorGrade",
            Self::Font => "font",
            Self::Video => "video",
            Self::BakedLighting => "bakedLighting",
            Self::TextureGraph => "textureGraph",
            Self::Bake => "bake",
            Self::VolumeTexture => "volumeTexture",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Image => &["png", "jpg", "jpeg", "webp", "dds", "hdr"],
            Self::Audio => &["ogg", "mp3", "wav", "flac"],
            Self::Material => &[],
            Self::LightProfile => &["ies"],
            Self::ColorGrade => &["cube"],
            Self::Font => &["ttf", "otf"],
            Self::Video => &["mp4", "m4v", "mov", "webm", "mkv"],
            Self::BakedLighting => &["astbake"],
            Self::TextureGraph => &["texgraph"],
            Self::Bake => &["bake"],
            Self::VolumeTexture => &["ktx2"],
        }
    }

    pub fn for_extension(extension: &str) -> Option<Self> {
        let extension = extension.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.extensions().contains(&extension.as_str()))
    }

    pub fn file_extensions() -> impl Iterator<Item = &'static str> {
        Self::ALL
            .into_iter()
            .flat_map(|kind| kind.extensions().iter().copied())
    }

    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Image => 128 * 1024 * 1024,
            Self::Audio => 64 * 1024 * 1024,
            Self::Material => 32 * 1024 * 1024,
            Self::LightProfile => 4 * 1024 * 1024,
            Self::ColorGrade => 64 * 1024 * 1024,
            Self::Font => 32 * 1024 * 1024,
            Self::Video => 4 * 1024 * 1024 * 1024,
            Self::BakedLighting => 512 * 1024 * 1024,
            Self::TextureGraph => 8 * 1024 * 1024,
            Self::Bake => 1024 * 1024,
            Self::VolumeTexture => 128 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetError {
    NotAnAsset,
    Invalid(String),
    NoProject,
    Missing(String),
    Refused(String),
    TooLarge {
        path: String,
        bytes: u64,
        limit: u64,
    },
    Io(String),
    StillMaking,
}

impl std::fmt::Display for AssetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAnAsset => write!(formatter, "not an {SCHEME} reference"),
            Self::Invalid(message) => write!(formatter, "{message}"),
            Self::NoProject => write!(
                formatter,
                "{SCHEME} references only resolve inside a project"
            ),
            Self::Missing(path) => write!(formatter, "there is no asset at {path}"),
            Self::Refused(message) => write!(formatter, "{message}"),
            Self::TooLarge { path, bytes, limit } => write!(
                formatter,
                "{path} is {bytes} bytes, over the {limit}-byte limit for its kind"
            ),
            Self::Io(message) => write!(formatter, "{message}"),
            Self::StillMaking => write!(formatter, "it is still being made; try again shortly"),
        }
    }
}

impl std::error::Error for AssetError {}

fn invalid(message: impl Into<String>) -> AssetError {
    AssetError::Invalid(message.into())
}

pub fn validate_name(name: &str) -> Result<(), AssetError> {
    if name.is_empty() {
        return Err(invalid("a name cannot be empty"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid(format!(
            "\"{name}\" is longer than {MAX_NAME_CHARS} characters"
        )));
    }
    if name == "." || name == ".." {
        return Err(invalid("a name cannot be . or .."));
    }
    if name.starts_with('.') {
        return Err(invalid(format!(
            "\"{name}\" starts with a dot, which hides it"
        )));
    }
    if name.ends_with('.') || name.ends_with(' ') || name.starts_with(' ') {
        return Err(invalid(format!(
            "\"{name}\" starts or ends with a space or ends with a dot"
        )));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')')))
    {
        return Err(invalid(format!(
            "\"{name}\" contains {bad:?}; names may use letters, digits, spaces and - _ . ( )"
        )));
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(invalid(format!(
            "\"{name}\" is a reserved device name on Windows"
        )));
    }
    Ok(())
}

pub fn sanitize_name(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in raw.chars() {
        let keep = c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')');
        if keep {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed: String = out
        .trim_matches(|c: char| c == ' ' || c == '-' || c == '.')
        .chars()
        .take(MAX_NAME_CHARS - 6)
        .collect();
    let trimmed = trimmed.trim_end_matches([' ', '-', '.']).to_owned();
    if trimmed.is_empty() || validate_name(&trimmed).is_err() {
        return "asset".to_owned();
    }
    trimmed
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetPath {
    folders: Vec<String>,
    name: String,
    kind: AssetKind,
}

impl AssetPath {
    pub fn new(kind: AssetKind, folders: &[&str], name: &str) -> Result<Self, AssetError> {
        if folders.len() > MAX_FOLDER_DEPTH {
            return Err(invalid(format!(
                "assets may be at most {MAX_FOLDER_DEPTH} folders deep"
            )));
        }
        for folder in folders {
            validate_name(folder)?;
        }
        validate_name(name)?;
        match kind {
            AssetKind::Material => {
                if AssetKind::of_name(name) != AssetKind::Material {
                    return Err(invalid(format!(
                        "\"{name}\" ends like a file; a material's name cannot"
                    )));
                }
            }
            _ => {
                let extension = name
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_ascii_lowercase())
                    .ok_or_else(|| invalid(format!("\"{name}\" has no extension")))?;
                if !kind.extensions().contains(&extension.as_str()) {
                    return Err(invalid(format!(
                        "\".{extension}\" is not {} file; {} files are {}",
                        match kind {
                            AssetKind::Audio => "an audio",
                            AssetKind::LightProfile => "a light profile",
                            AssetKind::ColorGrade => "a color grade",
                            AssetKind::Font => "a font",
                            _ => "an image",
                        },
                        kind.label(),
                        kind.extensions()
                            .iter()
                            .map(|extension| format!(".{extension}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )));
                }
            }
        }
        let path = Self {
            kind,
            folders: folders.iter().map(|folder| (*folder).to_owned()).collect(),
            name: name.to_owned(),
        };
        if path.content_id().len() > MAX_REFERENCE_BYTES {
            return Err(invalid("that asset path is too long"));
        }
        Ok(path)
    }

    pub fn parse(reference: &str) -> Result<Self, AssetError> {
        let (reference, picked) = split_output(reference.trim());
        let path = Self::parse_plain(reference)?;
        if !picked.is_empty() && path.kind != AssetKind::TextureGraph {
            return Err(invalid(
                "only a texture graph's reference names an output (#) or parameters (?)",
            ));
        }
        Ok(path)
    }

    fn parse_plain(reference: &str) -> Result<Self, AssetError> {
        if reference.len() > MAX_REFERENCE_BYTES {
            return Err(invalid("that asset path is too long"));
        }
        let relative = reference.strip_prefix(SCHEME).unwrap_or(reference);
        if relative.contains('\\') {
            return Err(invalid("asset paths use forward slashes"));
        }
        if relative.starts_with('/') {
            return Err(invalid("asset paths are relative to the project's assets"));
        }
        let mut segments: Vec<&str> = relative.split('/').collect();
        if segments.len() > 1 && segments.last() == Some(&"") {
            segments.pop();
        }
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err(invalid("an asset path cannot have empty segments"));
        }
        let Some((name, folders)) = segments.split_last() else {
            return Err(invalid("an asset path cannot be empty"));
        };
        if is_meta_name(name) {
            return Err(invalid("an asset's sidecar is not an asset"));
        }
        Self::new(AssetKind::of_name(name), folders, name)
    }

    pub fn kind(&self) -> AssetKind {
        self.kind
    }

    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn stem(&self) -> &str {
        match self.kind {
            AssetKind::Material => &self.name,
            _ => self
                .name
                .rsplit_once('.')
                .map_or(&self.name, |(stem, _)| stem),
        }
    }

    pub fn extension(&self) -> Option<String> {
        match self.kind {
            AssetKind::Material => None,
            _ => self
                .name
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_lowercase()),
        }
    }

    pub fn relative(&self) -> String {
        let mut out = self.folder();
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&self.name);
        out
    }

    pub fn folder(&self) -> String {
        self.folders.join("/")
    }

    pub fn content_id(&self) -> String {
        format!("{SCHEME}{}", self.relative())
    }

    pub fn written_by_import(&self) -> bool {
        self.kind == AssetKind::Image
            && matches!(&self.folders[..], [_, folder] if folder.eq_ignore_ascii_case("imported"))
            && self.stem().len() == 56
            && self.stem().bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub fn join(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        for folder in &self.folders {
            path.push(folder);
        }
        path.push(&self.name);
        path
    }

    pub fn moved(&self, folders: &[&str], name: &str) -> Result<Self, AssetError> {
        Self::new(self.kind, folders, name)
    }
}

impl std::fmt::Display for AssetPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.content_id())
    }
}

fn segments_of(path: &str, what: &str) -> Result<Vec<String>, AssetError> {
    let path = path.trim().trim_end_matches('/');
    let path = path.strip_prefix(SCHEME).unwrap_or(path);
    if path.contains('\\') || path.starts_with('/') {
        return Err(invalid(format!(
            "{what} are relative to the project's assets"
        )));
    }
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let segments: Vec<String> = path.split('/').map(str::to_owned).collect();
    for segment in &segments {
        validate_name(segment)?;
    }
    Ok(segments)
}

pub fn parse_folder(folder: &str) -> Result<Vec<String>, AssetError> {
    let segments = segments_of(folder, "folders")?;
    if segments.len() > MAX_FOLDER_DEPTH {
        return Err(invalid(format!(
            "assets may be at most {MAX_FOLDER_DEPTH} folders deep"
        )));
    }
    Ok(segments)
}

pub fn parse_entry(path: &str) -> Result<Vec<String>, AssetError> {
    let segments = segments_of(path, "assets")?;
    if segments.len() > MAX_FOLDER_DEPTH + 1 {
        return Err(invalid(format!(
            "assets may be at most {MAX_FOLDER_DEPTH} folders deep"
        )));
    }
    Ok(segments)
}

pub fn canonical_key(path: &str) -> String {
    path.trim().to_lowercase()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

pub fn names_entry(value: &str, target: &str) -> bool {
    let value = value.trim();
    let Some(head) = value.get(..target.len()) else {
        return false;
    };
    if canonical_key(head) != canonical_key(target) {
        return false;
    }
    let rest = &value[target.len()..];
    rest.is_empty() || rest.starts_with(['/', '#', '?'])
}

pub fn resolve(root: &Path, path: &AssetPath) -> Result<PathBuf, AssetError> {
    let mut current = root.to_path_buf();
    let mut components: Vec<&str> = path.folders.iter().map(String::as_str).collect();
    components.push(&path.name);
    let last = components.len() - 1;
    for (index, component) in components.into_iter().enumerate() {
        current.push(component);
        let metadata = asterune_platform::fs::symlink_metadata(&current).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AssetError::Missing(path.content_id())
            } else {
                AssetError::Io(format!("{}: {error}", current.display()))
            }
        })?;
        if metadata.file_type().is_symlink() {
            return Err(AssetError::Refused(format!(
                "{} goes through a symbolic link, which assets may not",
                path.content_id()
            )));
        }
        let want_directory = index < last || path.kind == AssetKind::Material;
        let expected_kind = if want_directory {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        if !expected_kind {
            return Err(AssetError::Refused(format!(
                "{} is not the {} it should be",
                path.content_id(),
                if want_directory { "folder" } else { "file" }
            )));
        }
    }
    let canonical_root = asterune_fs::canonicalize(root)
        .map_err(|error| AssetError::Io(format!("{}: {error}", root.display())))?;
    let canonical = asterune_fs::canonicalize(&current)
        .map_err(|error| AssetError::Io(format!("{}: {error}", current.display())))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(AssetError::Refused(format!(
            "{} resolves outside the project's assets",
            path.content_id()
        )));
    }
    Ok(current)
}

pub fn read_limited(file: &Path, limit: u64) -> Result<Vec<u8>, AssetError> {
    let mut options = asterune_platform::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc_o_nofollow());
    }
    let handle = options
        .open(file)
        .map_err(|error| AssetError::Io(format!("{}: {error}", file.display())))?;
    let metadata = handle
        .metadata()
        .map_err(|error| AssetError::Io(format!("{}: {error}", file.display())))?;
    if !metadata.is_file() {
        return Err(AssetError::Refused(format!(
            "{} is not a plain file",
            file.display()
        )));
    }
    let length = metadata.len();
    if length > limit {
        return Err(AssetError::TooLarge {
            path: file.display().to_string(),
            bytes: length,
            limit,
        });
    }
    let mut bytes = Vec::with_capacity(length as usize);
    handle
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| AssetError::Io(format!("{}: {error}", file.display())))?;
    if bytes.len() as u64 > limit {
        return Err(AssetError::TooLarge {
            path: file.display().to_string(),
            bytes: bytes.len() as u64,
            limit,
        });
    }
    Ok(bytes)
}

#[cfg(unix)]
fn libc_o_nofollow() -> i32 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        0o400000
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        0
    }
}

fn root_cell() -> &'static RwLock<Option<Option<PathBuf>>> {
    static ROOT: OnceLock<RwLock<Option<Option<PathBuf>>>> = OnceLock::new();
    ROOT.get_or_init(|| RwLock::new(None))
}

pub fn set_project_root(root: Option<PathBuf>) {
    if let Ok(mut cell) = root_cell().write() {
        *cell = Some(root);
    }
    bump_library_generation();
}

thread_local! {
    static THREAD_ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

pub fn set_thread_project_root(root: Option<PathBuf>) {
    THREAD_ROOT.set(root);
}

pub fn thread_project_root() -> Option<PathBuf> {
    THREAD_ROOT.with_borrow(Clone::clone)
}

pub fn project_root() -> Option<PathBuf> {
    if let Some(root) = thread_project_root() {
        return Some(root);
    }
    if let Ok(cell) = root_cell().read()
        && let Some(root) = cell.as_ref()
    {
        return root.clone();
    }
    asterune_env::PROJECT_ASSETS
        .os()
        .map(PathBuf::from)
        .filter(|path| asterune_platform::fs::is_absolute(path))
}

fn generation_cell() -> &'static std::sync::atomic::AtomicU64 {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    &GENERATION
}

pub fn bump_library_generation() {
    generation_cell().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub fn library_generation() -> u64 {
    generation_cell().load(std::sync::atomic::Ordering::Relaxed)
}

struct Touched {
    count: u64,
    paths: VecDeque<(u64, String)>,
    forgotten: u64,
}

const TOUCHED_KEPT: usize = 256;

fn touched_cell() -> &'static std::sync::Mutex<Touched> {
    static TOUCHED: std::sync::Mutex<Touched> = std::sync::Mutex::new(Touched {
        count: 0,
        paths: VecDeque::new(),
        forgotten: 0,
    });
    &TOUCHED
}

pub fn touch_assets(paths: impl IntoIterator<Item = String>) {
    let paths: Vec<String> = paths.into_iter().collect();
    if paths.is_empty() {
        return;
    }
    let Ok(mut touched) = touched_cell().lock() else {
        bump_library_generation();
        return;
    };
    touched.count += 1;
    let count = touched.count;
    touched
        .paths
        .extend(paths.into_iter().map(|path| (count, path)));
    while touched.paths.len() > TOUCHED_KEPT {
        if let Some((count, _)) = touched.paths.pop_front() {
            touched.forgotten = count;
        }
    }
}

pub fn touched_count() -> u64 {
    touched_cell().lock().map_or(0, |touched| touched.count)
}

struct Made {
    count: u64,
    waiting: Vec<std::task::Waker>,
}

fn made_cell() -> MutexGuard<'static, Made> {
    static MADE: Mutex<Made> = Mutex::new(Made {
        count: 0,
        waiting: Vec::new(),
    });
    MADE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn made_count() -> u64 {
    made_cell().count
}

pub fn note_made() {
    let waiting = {
        let mut made = made_cell();
        made.count += 1;
        std::mem::take(&mut made.waiting)
    };
    waiting.into_iter().for_each(std::task::Waker::wake);
}

pub fn still_making(reference: &str) -> bool {
    let generated = AssetPath::parse(reference).is_ok_and(|path| path.kind() != AssetKind::Image);
    generated
        && matches!(
            read_content(reference, AssetKind::Image),
            Err(AssetError::StillMaking)
        )
}

pub fn made_after(seen: u64) -> impl Future<Output = ()> {
    std::future::poll_fn(move |context| {
        let mut made = made_cell();
        if made.count != seen {
            return std::task::Poll::Ready(());
        }
        made.waiting.push(context.waker().clone());
        std::task::Poll::Pending
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetChange {
    Nothing,
    Everything,
    Files(Vec<String>),
}

impl AssetChange {
    pub fn reaches(&self, reference: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::Everything => true,
            Self::Files(paths) => {
                let path = split_output(reference.trim()).0;
                paths.iter().any(|touched| touched == path)
            }
        }
    }
}

impl AssetChange {
    pub fn mentioned_in(&self, key: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::Everything => true,
            Self::Files(paths) => paths.iter().any(|path| {
                key.match_indices(path.as_str()).any(|(at, _)| {
                    key[at + path.len()..]
                        .chars()
                        .next()
                        .is_none_or(|next| matches!(next, '#' | '?' | '|' | ':'))
                })
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetWatch {
    generation: u64,
    touched: u64,
}

impl Default for AssetWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetWatch {
    pub fn new() -> Self {
        Self {
            generation: library_generation(),
            touched: touched_count(),
        }
    }

    pub fn poll(&mut self) -> AssetChange {
        let generation = library_generation();
        if generation != self.generation {
            *self = Self::new();
            return AssetChange::Everything;
        }
        let Ok(touched) = touched_cell().lock() else {
            return AssetChange::Nothing;
        };
        if touched.count == self.touched {
            return AssetChange::Nothing;
        }
        let since = self.touched;
        self.touched = touched.count;
        if touched.forgotten > since {
            return AssetChange::Everything;
        }
        let mut paths: Vec<String> = touched
            .paths
            .iter()
            .filter(|(count, _)| *count > since)
            .map(|(_, path)| path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        AssetChange::Files(paths)
    }
}

pub fn split_output(reference: &str) -> (&str, &str) {
    match reference.find(['#', '?']) {
        Some(at) => reference.split_at(at),
        None => (reference, ""),
    }
}

pub struct ImageGenerator {
    pub kind: AssetKind,
    pub generate: fn(path: &AssetPath, bytes: &[u8], picked: &str) -> Result<Vec<u8>, AssetError>,
}

inventory::collect!(ImageGenerator);

fn image_generator(kind: AssetKind) -> Option<&'static ImageGenerator> {
    inventory::iter::<ImageGenerator>
        .into_iter()
        .find(|generator| generator.kind == kind)
}

pub fn resolve_content(reference: &str) -> Result<(AssetPath, PathBuf), AssetError> {
    if !reference.trim().starts_with(SCHEME) {
        return Err(AssetError::NotAnAsset);
    }
    let path = AssetPath::parse(reference)?;
    let root = project_root().ok_or(AssetError::NoProject)?;
    let file = resolve(&root, &path)?;
    Ok((path, file))
}

pub fn locate_content(reference: &str) -> Result<(AssetPath, Located), AssetError> {
    if !reference.trim().starts_with(SCHEME) {
        return Err(AssetError::NotAnAsset);
    }
    let path = AssetPath::parse(reference)?;
    let located = locate(&path)?;
    Ok((path, located))
}

pub fn locate(path: &AssetPath) -> Result<Located, AssetError> {
    if let Some(shipped) = shipped() {
        return shipped.locate(path);
    }
    let root = project_root().ok_or(AssetError::NoProject)?;
    resolve(&root, path).map(Located::File)
}

pub fn read_content(reference: &str, kind: AssetKind) -> Result<Vec<u8>, AssetError> {
    let (path, located) = locate_content(reference)?;
    if kind == AssetKind::Image
        && let Some(generator) = image_generator(path.kind())
    {
        let bytes = located.read(path.kind().max_bytes())?;
        let (_, picked) = split_output(reference.trim());
        return (generator.generate)(&path, &bytes, picked).map_err(|error| match error {
            AssetError::StillMaking => error,
            error => invalid(format!("{}: {error}", path.content_id())),
        });
    }
    if path.kind() != kind {
        return Err(invalid(format!(
            "{} is {}, not {}",
            path.content_id(),
            path.kind().label().to_lowercase(),
            kind.label().to_lowercase()
        )));
    }
    located.read(kind.max_bytes())
}

pub trait ReadSeek: Read + std::io::Seek + Send {}

impl<T: Read + std::io::Seek + Send> ReadSeek for T {}

#[derive(Clone, Debug)]
pub enum Located {
    File(PathBuf),
    Stored {
        volume: asterune_volume::Volume,
        path: String,
    },
}

impl Located {
    pub fn read(&self, limit: u64) -> Result<Vec<u8>, AssetError> {
        match self {
            Self::File(file) => read_limited(file, limit),
            Self::Stored { volume, path } => volume
                .read_limited(path, limit)
                .map_err(|error| shipped_error(path, error)),
        }
    }

    pub fn open(&self) -> Result<Box<dyn ReadSeek>, AssetError> {
        match self {
            Self::File(file) => asterune_platform::fs::File::open(file)
                .map(|file| Box::new(std::io::BufReader::new(file)) as Box<dyn ReadSeek>)
                .map_err(|error| AssetError::Io(format!("{}: {error}", file.display()))),
            Self::Stored { volume, path } => volume
                .reader(path)
                .map(|reader| Box::new(reader) as Box<dyn ReadSeek>)
                .map_err(|error| shipped_error(path, error)),
        }
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> Result<u64, AssetError> {
        match self {
            Self::File(file) => asterune_platform::fs::metadata(file)
                .map(|metadata| metadata.len())
                .map_err(|error| AssetError::Io(format!("{}: {error}", file.display()))),
            Self::Stored { volume, path } => volume
                .entry(path)
                .map(|entry| entry.len)
                .ok_or_else(|| AssetError::Missing(path.clone())),
        }
    }

    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::File(file) => Some(file),
            Self::Stored { .. } => None,
        }
    }

    pub fn child(&self, name: &str) -> Result<Located, AssetError> {
        validate_name(name)?;
        match self {
            Self::File(directory) => MaterialAsset::map_file(directory, name).map(Self::File),
            Self::Stored { volume, path } => {
                let child = format!("{path}/{name}");
                if volume.contains(&child) {
                    Ok(Self::Stored {
                        volume: volume.clone(),
                        path: child,
                    })
                } else {
                    Err(AssetError::Missing(child))
                }
            }
        }
    }
}

fn shipped_error(path: &str, error: asterune_volume::Error) -> AssetError {
    match error {
        asterune_volume::Error::NotFound(_) => AssetError::Missing(path.to_owned()),
        asterune_volume::Error::TooLarge { path, bytes, limit } => {
            AssetError::TooLarge { path, bytes, limit }
        }
        other => AssetError::Io(format!("{path}: {other}")),
    }
}

#[derive(Clone, Debug)]
pub struct ShippedAssets {
    pub volume: asterune_volume::Volume,
    pub folder: String,
}

pub const COOKED_MATERIAL_FILE: &str = "material.astmat";

impl ShippedAssets {
    pub fn new(volume: asterune_volume::Volume, folder: &str) -> Self {
        Self {
            volume,
            folder: folder.trim_matches('/').to_owned(),
        }
    }

    fn path_of(&self, relative: &str) -> String {
        if self.folder.is_empty() {
            relative.to_owned()
        } else {
            format!("{}/{relative}", self.folder)
        }
    }

    pub fn read_file(&self, relative: &str, limit: u64) -> Result<Vec<u8>, AssetError> {
        let stored = self.path_of(relative);
        self.volume
            .read_limited(&stored, limit)
            .map_err(|error| shipped_error(relative, error))
    }

    pub fn built_in_materials(&self) -> Option<Vec<u8>> {
        self.volume
            .read(crate::materials::library::SHIPPED_FILE)
            .ok()
    }

    pub fn info(&self, relative: &str) -> Option<(bool, u64)> {
        let stored = self.path_of(relative);
        if let Some(entry) = self.volume.entry(&stored) {
            return Some((false, entry.len));
        }
        (relative.is_empty() || self.volume.is_dir(&stored)).then_some((true, 0))
    }

    pub fn list_folder(&self, relative: &str) -> Vec<(String, bool, u64)> {
        let stored = self.path_of(relative);
        let prefix = if stored.is_empty() {
            String::new()
        } else {
            format!("{stored}/")
        };
        let mut listed: Vec<(String, bool, u64)> = Vec::new();
        for entry in self.volume.list(&stored) {
            let Some(rest) = entry.path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((folder, _)) => {
                    if listed.last().is_none_or(|(name, _, _)| name != folder) {
                        listed.push((folder.to_owned(), true, 0));
                    }
                }
                None => listed.push((rest.to_owned(), false, entry.len)),
            }
        }
        listed
    }

    pub fn locate(&self, path: &AssetPath) -> Result<Located, AssetError> {
        let stored = self.path_of(&path.relative());
        let present = if path.kind() == AssetKind::Material {
            self.volume.is_dir(&stored)
        } else {
            self.volume.contains(&stored)
        };
        if !present {
            return Err(AssetError::Missing(path.content_id()));
        }
        Ok(Located::Stored {
            volume: self.volume.clone(),
            path: stored,
        })
    }

    pub fn materials(&self) -> Vec<AssetPath> {
        let prefix = self.path_of("");
        let mut found = Vec::new();
        for entry in self.volume.list(&prefix) {
            let Some(relative) = entry.path.strip_prefix(&prefix) else {
                continue;
            };
            let Some(folder) = relative.strip_suffix(&format!("/{MATERIAL_FILE}")) else {
                continue;
            };
            let mut parts: Vec<&str> = folder.split('/').collect();
            let Some(name) = parts.pop() else {
                continue;
            };
            if let Ok(path) = AssetPath::new(AssetKind::Material, &parts, name) {
                found.push(path);
            }
        }
        found
    }
}

fn shipped_cell() -> &'static RwLock<Option<ShippedAssets>> {
    static SHIPPED: OnceLock<RwLock<Option<ShippedAssets>>> = OnceLock::new();
    SHIPPED.get_or_init(|| RwLock::new(None))
}

pub fn mount_shipped(assets: Option<ShippedAssets>) {
    if let Ok(mut cell) = shipped_cell().write() {
        *cell = assets;
    }
    bump_library_generation();
}

pub fn shipped() -> Option<ShippedAssets> {
    shipped_cell().read().ok().and_then(|cell| cell.clone())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexEntry {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteRef>,
}

impl IndexEntry {
    pub fn is_empty(&self) -> bool {
        self.source.is_empty() && self.remote.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRef {
    pub asset_id: String,
    pub sha256: String,
}

pub fn meta_path(root: &Path, relative: &str) -> PathBuf {
    root.join(format!("{relative}{META_SUFFIX}"))
}

pub fn is_meta_name(name: &str) -> bool {
    name.ends_with(META_SUFFIX)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetIndex {
    pub assets: BTreeMap<String, IndexEntry>,
    pub quarantined: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryProblem {
    pub path: String,
    pub reason: String,
}

fn index_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(Default::default)
}

pub struct IndexWrite {
    root: PathBuf,
    before: AssetIndex,
    index: AssetIndex,
    problems: Vec<EntryProblem>,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl IndexWrite {
    pub fn index(&self) -> &AssetIndex {
        &self.index
    }

    pub fn problems(&self) -> &[EntryProblem] {
        &self.problems
    }

    pub fn index_mut(&mut self) -> &mut AssetIndex {
        &mut self.index
    }

    pub fn commit(self) -> Result<(), AssetError> {
        self.index.write_changes(&self.root, &self.before)
    }
}

impl AssetIndex {
    pub fn read(root: &Path) -> Result<Self, AssetError> {
        Ok(Self::read_reporting(root)?.0)
    }

    pub fn read_reporting(root: &Path) -> Result<(Self, Vec<EntryProblem>), AssetError> {
        let mut index = Self::default();
        let mut problems = Vec::new();
        if !asterune_platform::fs::is_dir(root) {
            return Ok((index, problems));
        }
        let mut stack = vec![root.to_path_buf()];
        let mut walked = 0usize;
        while let Some(directory) = stack.pop() {
            let entries = asterune_platform::fs::read_dir(&directory)
                .map_err(|error| AssetError::Io(format!("{}: {error}", directory.display())))?;
            for entry in entries.flatten() {
                walked += 1;
                if walked > MAX_WALK_ENTRIES {
                    return Err(AssetError::Refused(format!(
                        "{} holds more than {MAX_WALK_ENTRIES} entries",
                        root.display()
                    )));
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !kind.is_file() || !is_meta_name(&name) {
                    continue;
                }
                let relative = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let relative = relative[..relative.len() - META_SUFFIX.len()].to_owned();
                let bytes = read_limited(&path, 1024 * 1024)?;
                let value: Result<serde_json::Value, _> = serde_json::from_slice(&bytes);
                let entry = value
                    .as_ref()
                    .map_err(|error| error.to_string())
                    .and_then(|value| {
                        serde_json::from_value::<IndexEntry>(value.clone())
                            .map_err(|error| error.to_string())
                    });
                let reason = match (AssetPath::parse(&relative), &entry) {
                    (Err(error), _) => Some(error.to_string()),
                    (Ok(_), Err(error)) => Some(error.clone()),
                    _ => None,
                };
                match reason {
                    Some(reason) => {
                        problems.push(EntryProblem {
                            path: relative.clone(),
                            reason,
                        });
                        index
                            .quarantined
                            .insert(relative, value.unwrap_or(serde_json::Value::Null));
                    }
                    None => {
                        index.assets.insert(relative, entry.expect("checked above"));
                    }
                }
            }
        }
        Ok((index, problems))
    }

    pub fn write(&self, root: &Path) -> Result<(), AssetError> {
        let before = Self::read(root)?;
        self.write_changes(root, &before)
    }

    fn write_changes(&self, root: &Path, before: &Self) -> Result<(), AssetError> {
        for (path, entry) in &self.assets {
            if entry.is_empty() || before.assets.get(path) == Some(entry) {
                continue;
            }
            let file = meta_path(root, path);
            let mut json = serde_json::to_string_pretty(entry)
                .map_err(|error| AssetError::Io(error.to_string()))?;
            json.push('\n');
            if let Some(parent) = file.parent() {
                asterune_platform::fs::create_dir_all(parent)
                    .map_err(|error| AssetError::Io(format!("{}: {error}", parent.display())))?;
            }
            asterune_fs::atomic::write(&file, json.as_bytes())
                .map_err(|error| AssetError::Io(format!("{}: {error}", file.display())))?;
        }
        let gone = before
            .assets
            .keys()
            .filter(|path| self.assets.get(*path).is_none_or(IndexEntry::is_empty))
            .chain(
                before
                    .quarantined
                    .keys()
                    .filter(|path| !self.quarantined.contains_key(*path))
                    .filter(|path| self.assets.get(*path).is_none_or(IndexEntry::is_empty)),
            );
        for path in gone {
            let file = meta_path(root, path);
            match asterune_platform::fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(AssetError::Io(format!("{}: {error}", file.display()))),
            }
        }
        Ok(())
    }

    pub fn begin(root: &Path) -> Result<IndexWrite, AssetError> {
        let guard = index_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (index, problems) = Self::read_reporting(root)?;
        Ok(IndexWrite {
            root: root.to_path_buf(),
            before: index.clone(),
            index,
            problems,
            _guard: guard,
        })
    }

    pub fn get(&self, path: &AssetPath) -> Option<&IndexEntry> {
        self.assets.get(&path.relative())
    }

    pub fn holds(&self, path: &str) -> bool {
        self.assets.contains_key(path) || self.quarantined.contains_key(path)
    }

    pub fn adopt(&mut self, path: String, entry: IndexEntry) {
        self.quarantined.remove(&path);
        self.assets.insert(path, entry);
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        fn under(key: &str, from: &str) -> bool {
            key == from || key.starts_with(&format!("{from}/"))
        }
        let moved: Vec<(String, IndexEntry)> = self
            .assets
            .iter()
            .filter(|(key, _)| under(key, from))
            .map(|(key, entry)| (format!("{to}{}", &key[from.len()..]), entry.clone()))
            .collect();
        self.assets.retain(|key, _| !under(key, from));
        self.assets.extend(moved);
        let moved: Vec<(String, serde_json::Value)> = self
            .quarantined
            .iter()
            .filter(|(key, _)| under(key, from))
            .map(|(key, value)| (format!("{to}{}", &key[from.len()..]), value.clone()))
            .collect();
        self.quarantined.retain(|key, _| !under(key, from));
        self.quarantined.extend(moved);
    }

    pub fn remove(&mut self, path: &str) {
        let under = |key: &String| key == path || key.starts_with(&format!("{path}/"));
        self.assets.retain(|key, _| !under(key));
        self.quarantined.retain(|key, _| !under(key));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: AssetPath,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Completeness {
    #[default]
    Complete,
    Partial(Vec<String>),
}

impl Completeness {
    pub fn is_authoritative(&self) -> bool {
        matches!(self, Self::Complete)
    }

    pub fn reasons(&self) -> &[String] {
        match self {
            Self::Complete => &[],
            Self::Partial(reasons) => reasons,
        }
    }

    fn fell_short(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        match self {
            Self::Complete => *self = Self::Partial(vec![reason]),
            Self::Partial(reasons) => {
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub assets: Vec<Found>,
    pub folders: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub conflicts: Vec<Skipped>,
    pub completeness: Completeness,
}

impl Library {
    pub fn of_kind(&self, kind: AssetKind) -> impl Iterator<Item = &Found> {
        self.assets
            .iter()
            .filter(move |found| found.path.kind() == kind)
    }

    pub fn truncated(&self) -> bool {
        !self.completeness.is_authoritative()
    }
}

struct Budget {
    considered: usize,
    walked: usize,
}

pub fn scan(root: &Path) -> Library {
    scan_bounded(root, MAX_SCAN_ENTRIES, MAX_WALK_ENTRIES)
}

pub fn scan_bounded(root: &Path, considered: usize, walked: usize) -> Library {
    let mut library = Library::default();
    let mut budget = Budget { considered, walked };
    match asterune_platform::fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() => {
            walk(root, &mut Vec::new(), &mut library, &mut budget);
        }
        Ok(_) => library
            .completeness
            .fell_short("assets/ is not a plain folder"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => library
            .completeness
            .fell_short(format!("assets/ could not be read: {error}")),
    }
    library.assets.sort_by(|a, b| a.path.cmp(&b.path));
    library.folders.sort();
    library.conflicts.sort();
    library
}

fn walk(directory: &Path, folders: &mut Vec<String>, library: &mut Library, budget: &mut Budget) {
    let here = if folders.is_empty() {
        "assets/".to_owned()
    } else {
        folders.join("/")
    };
    let read = match asterune_platform::fs::read_dir(directory) {
        Ok(read) => read,
        Err(error) => {
            library
                .completeness
                .fell_short(format!("{here} could not be read: {error}"));
            return;
        }
    };
    let mut entries = Vec::new();
    for entry in read {
        match entry {
            Ok(entry) => entries.push(entry),
            Err(error) => library
                .completeness
                .fell_short(format!("an entry of {here} could not be read: {error}")),
        }
    }
    entries.sort_by_key(|entry| entry.file_name());
    let mut by_key: BTreeMap<String, String> = BTreeMap::new();
    for entry in entries {
        if budget.walked == 0 {
            library
                .completeness
                .fell_short("there are more files and folders under assets/ than one scan walks");
            return;
        }
        budget.walked -= 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || is_meta_name(&name) {
            continue;
        }
        if budget.considered == 0 {
            library
                .completeness
                .fell_short("there are more assets and folders under assets/ than one scan reads");
            return;
        }
        budget.considered -= 1;
        let display = {
            let mut parts = folders.clone();
            parts.push(name.clone());
            parts.join("/")
        };
        if let Some(first) = by_key.insert(canonical_key(&name), name.clone())
            && first != name
        {
            library.conflicts.push(Skipped {
                path: display.clone(),
                reason: format!(
                    "is the same file as \"{first}\" on Windows and macOS; rename one of them"
                ),
            });
        }
        let metadata = match asterune_platform::fs::symlink_metadata(entry.path()) {
            Ok(metadata) => metadata,
            Err(error) => {
                library
                    .completeness
                    .fell_short(format!("{display} could not be read: {error}"));
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            library.skipped.push(Skipped {
                path: display,
                reason: "is a symbolic link".to_owned(),
            });
            continue;
        }
        let folder_refs: Vec<&str> = folders.iter().map(String::as_str).collect();
        if metadata.is_dir() {
            if is_plain_file(&entry.path().join(MATERIAL_FILE)) {
                match AssetPath::new(AssetKind::Material, &folder_refs, &name) {
                    Ok(path) => {
                        let bytes = directory_bytes(&entry.path());
                        library.assets.push(Found { path, bytes });
                    }
                    Err(error) => library.skipped.push(Skipped {
                        path: display,
                        reason: error.to_string(),
                    }),
                }
                continue;
            }
            if let Err(error) = validate_name(&name) {
                library.skipped.push(Skipped {
                    path: display,
                    reason: error.to_string(),
                });
                continue;
            }
            if folders.len() >= MAX_FOLDER_DEPTH {
                library.skipped.push(Skipped {
                    path: display,
                    reason: format!("is deeper than {MAX_FOLDER_DEPTH} folders"),
                });
                continue;
            }
            folders.push(name);
            library.folders.push(folders.join("/"));
            walk(&entry.path(), folders, library, budget);
            folders.pop();
            continue;
        }
        if !metadata.is_file() {
            library.skipped.push(Skipped {
                path: display,
                reason: "is not a regular file".to_owned(),
            });
            continue;
        }
        let kind = AssetKind::of_name(&name);
        if kind == AssetKind::Material {
            library.skipped.push(Skipped {
                path: display,
                reason: format!(
                    "is not a file the library keeps ({})",
                    AssetKind::file_extensions().collect::<Vec<_>>().join(", ")
                ),
            });
            continue;
        }
        match AssetPath::new(kind, &folder_refs, &name) {
            Ok(path) if metadata.len() <= kind.max_bytes() => library.assets.push(Found {
                path,
                bytes: metadata.len(),
            }),
            Ok(_) => library.skipped.push(Skipped {
                path: display,
                reason: format!("is larger than {} MB", kind.max_bytes() / (1024 * 1024)),
            }),
            Err(error) => library.skipped.push(Skipped {
                path: display,
                reason: error.to_string(),
            }),
        }
    }
}

fn is_plain_file(path: &Path) -> bool {
    asterune_platform::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

pub fn count_materials(root: &Path, stop_at: usize) -> usize {
    fn count(directory: &Path, depth: usize, found: &mut usize, stop_at: usize) {
        if *found >= stop_at || depth > MAX_FOLDER_DEPTH {
            return;
        }
        let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            if *found >= stop_at {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(metadata) = asterune_platform::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                continue;
            }
            if is_plain_file(&entry.path().join(MATERIAL_FILE)) {
                *found += 1;
                continue;
            }
            count(&entry.path(), depth + 1, found, stop_at);
        }
    }
    let mut found = 0;
    count(root, 0, &mut found, stop_at);
    found
}

fn directory_bytes(directory: &Path) -> u64 {
    asterune_platform::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| asterune_platform::fs::symlink_metadata(entry.path()).ok())
                .filter(|metadata| metadata.is_file())
                .map(|metadata| metadata.len())
                .sum()
        })
        .unwrap_or(0)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialMaps {
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metalness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
}

impl MaterialMaps {
    pub fn files(&self) -> Vec<(&'static str, &str)> {
        let mut files = vec![("color", self.color.as_str())];
        for (label, file) in [
            ("normal", &self.normal),
            ("roughness", &self.roughness),
            ("metalness", &self.metalness),
            ("occlusion", &self.occlusion),
            ("height", &self.height),
        ] {
            if let Some(file) = file {
                files.push((label, file.as_str()));
            }
        }
        files
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MaterialTuning {
    pub tiling: f32,
    pub normal_strength: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub color_influence: f32,
    pub brightness: f32,
}

impl Default for MaterialTuning {
    fn default() -> Self {
        Self {
            tiling: 0.28,
            normal_strength: 1.0,
            roughness: 1.0,
            metallic: 1.0,
            color_influence: 0.0,
            brightness: 1.0,
        }
    }
}

impl MaterialTuning {
    pub fn clamped(self) -> Self {
        let defaults = Self::default();
        let clamp = |value: f32, low: f32, high: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                fallback
            }
        };
        Self {
            tiling: clamp(self.tiling, 0.001, 64.0, defaults.tiling),
            normal_strength: clamp(self.normal_strength, 0.0, 4.0, defaults.normal_strength),
            roughness: clamp(self.roughness, 0.0, 1.0, defaults.roughness),
            metallic: clamp(self.metallic, 0.0, 1.0, defaults.metallic),
            color_influence: clamp(self.color_influence, 0.0, 1.0, defaults.color_influence),
            brightness: clamp(self.brightness, 0.0, 4.0, defaults.brightness),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialAsset {
    pub format: u32,
    pub base: String,
    pub maps: MaterialMaps,
    #[serde(default)]
    pub tuning: MaterialTuning,
    #[serde(skip)]
    pub unknown: Vec<UnknownKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnknownKey {
    section: &'static str,
    name: String,
    value: serde_json::Value,
}

impl std::fmt::Display for UnknownKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { section, name, .. } = self;
        let dot = if section.is_empty() { "" } else { "." };
        let known = MATERIAL_KEYS.iter().find(|(known, _)| known == section);
        let known = known.map_or(String::new(), |(_, keys)| keys.join(", "));
        write!(
            f,
            "\"{section}{dot}{name}\" is ignored: it is none of {known}"
        )
    }
}

const MATERIAL_KEYS: [(&str, &[&str]); 3] = [
    ("", &["format", "base", "maps", "tuning"]),
    (
        "maps",
        &[
            "color",
            "normal",
            "roughness",
            "metalness",
            "occlusion",
            "height",
        ],
    ),
    (
        "tuning",
        &[
            "tiling",
            "normalStrength",
            "roughness",
            "metallic",
            "colorInfluence",
            "brightness",
        ],
    ),
];

fn take_unknown(file: &mut serde_json::Value) -> Vec<UnknownKey> {
    let mut unknown = Vec::new();
    for (section, keys) in MATERIAL_KEYS {
        let object = if section.is_empty() {
            file.as_object_mut()
        } else {
            file.get_mut(section)
                .and_then(|value| value.as_object_mut())
        };
        let Some(object) = object else { continue };
        let names: Vec<String> = object
            .keys()
            .filter(|name| !keys.contains(&name.as_str()))
            .cloned()
            .collect();
        for name in names {
            if let Some(value) = object.remove(&name) {
                unknown.push(UnknownKey {
                    section,
                    name,
                    value,
                });
            }
        }
    }
    unknown
}

impl MaterialAsset {
    pub fn read_located(directory: &Located) -> Result<Self, AssetError> {
        match directory {
            Located::File(directory) => Self::read(directory),
            Located::Stored { .. } => {
                let bytes = directory.child(MATERIAL_FILE)?.read(64 * 1024)?;
                Self::parse(&bytes, MATERIAL_FILE)
            }
        }
    }

    fn parse(bytes: &[u8], what: &str) -> Result<Self, AssetError> {
        let asset = serde_json::from_slice(bytes).or_else(|error| {
            let refused = |error: serde_json::Error| invalid(format!("{what}: {error}"));
            let Ok(mut file) = serde_json::from_slice(bytes) else {
                return Err(refused(error));
            };
            let unknown = take_unknown(&mut file);
            if unknown.is_empty() {
                return Err(refused(error));
            }
            let asset: Self = serde_json::from_value(file).map_err(|error| {
                let unknown: Vec<String> = unknown.iter().map(ToString::to_string).collect();
                invalid(format!("{what}: {error} ({})", unknown.join("; ")))
            })?;
            Ok(Self { unknown, ..asset })
        })?;
        asset.validate()?;
        Ok(asset)
    }

    pub fn to_json(&self) -> Result<String, AssetError> {
        let written = |error: serde_json::Error| AssetError::Io(error.to_string());
        let mut file = serde_json::to_value(self).map_err(written)?;
        for key in &self.unknown {
            let object = if key.section.is_empty() {
                file.as_object_mut()
            } else {
                file.get_mut(key.section)
                    .and_then(|value| value.as_object_mut())
            };
            if let Some(object) = object {
                object.insert(key.name.clone(), key.value.clone());
            }
        }
        let mut json = if self.unknown.is_empty() {
            serde_json::to_string_pretty(self)
        } else {
            serde_json::to_string_pretty(&file)
        }
        .map_err(written)?;
        json.push('\n');
        Ok(json)
    }

    pub fn read(directory: &Path) -> Result<Self, AssetError> {
        let file = directory.join(MATERIAL_FILE);
        match asterune_platform::fs::symlink_metadata(&file) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => {
                return Err(AssetError::Refused(format!(
                    "{} is not a plain file",
                    file.display()
                )));
            }
            Err(_) => return Err(AssetError::Missing(file.display().to_string())),
        }
        let bytes = read_limited(&file, 64 * 1024)?;
        Self::parse(&bytes, &file.display().to_string())
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.format != 1 {
            return Err(invalid(format!(
                "material format {} is not one this build reads",
                self.format
            )));
        }
        if !MATERIALS.iter().any(|(name, _)| *name == self.base) || self.base == "Air" {
            return Err(invalid(format!(
                "\"{}\" is not a material a part can be",
                self.base
            )));
        }
        for (label, file) in self.maps.files() {
            validate_name(file)?;
            let extension = file
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_lowercase())
                .unwrap_or_default();
            if !AssetKind::Image.extensions().contains(&extension.as_str()) {
                return Err(invalid(format!(
                    "the {label} map \"{file}\" is not an image"
                )));
            }
        }
        Ok(())
    }

    pub fn map_file(directory: &Path, file: &str) -> Result<PathBuf, AssetError> {
        validate_name(file)?;
        let path = directory.join(file);
        match asterune_platform::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => Ok(path),
            Ok(_) => Err(AssetError::Refused(format!(
                "{} is not a plain file",
                path.display()
            ))),
            Err(_) => Err(AssetError::Missing(path.display().to_string())),
        }
    }

    pub fn write(&self, directory: &Path) -> Result<(), AssetError> {
        self.validate()?;
        let json = self.to_json()?;
        let file = directory.join(MATERIAL_FILE);
        asterune_platform::fs::write(&file, json)
            .map_err(|error| AssetError::Io(format!("{}: {error}", file.display())))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod touch_tests {
    use super::*;

    static LOG: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn watch_reports_changes_since_last_poll() {
        let _log = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut watch = AssetWatch::new();
        assert_eq!(watch.poll(), AssetChange::Nothing);
        touch_assets(["asset://T/Rock.texgraph".to_owned()]);
        let change = watch.poll();
        assert!(change.reaches("asset://T/Rock.texgraph#Color?seed=2"));
        assert!(!change.reaches("asset://T/Rocks.texgraph#Color"));
        assert_eq!(watch.poll(), AssetChange::Nothing);
        touch_assets(Vec::new());
        assert_eq!(
            watch.poll(),
            AssetChange::Nothing,
            "an empty touch changes nothing"
        );
    }

    #[test]
    fn expired_watch_reports_all_files() {
        let _log = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut watch = AssetWatch::new();
        for index in 0..=TOUCHED_KEPT {
            touch_assets([format!("asset://T/{index}.png")]);
        }
        assert_eq!(watch.poll(), AssetChange::Everything);
        bump_library_generation();
        assert_eq!(watch.poll(), AssetChange::Everything);
    }
}
