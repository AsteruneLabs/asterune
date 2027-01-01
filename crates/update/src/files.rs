use std::io;
use std::path::{Path, PathBuf};

use asterune_version::Version;
use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileList {
    pub schema: u32,
    pub version: Version,
    pub target: String,
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub blake3: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl FileList {
    pub fn get(&self, path: &str) -> Option<&FileEntry> {
        self.files
            .binary_search_by(|entry| entry.path.as_str().cmp(path))
            .ok()
            .map(|index| &self.files[index])
    }

    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|entry| entry.size).sum()
    }

    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).expect("a file list serializes");
        json.push('\n');
        json
    }
}

pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(asterune_platform::fs::File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

pub fn scan(root: &Path, version: Version, target: &str) -> io::Result<FileList> {
    let mut files = Vec::new();
    walk(root, root, &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(FileList {
        schema: SCHEMA,
        version,
        target: target.to_owned(),
        files,
    })
}

fn walk(root: &Path, directory: &Path, files: &mut Vec<FileEntry>) -> io::Result<()> {
    let mut entries: Vec<_> =
        asterune_platform::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        let relative = relative(root, &path);
        if kind.is_symlink() {
            let target = asterune_platform::fs::read_link(&path)?;
            let text = target.to_string_lossy().replace('\\', "/");
            files.push(FileEntry {
                path: relative,
                size: 0,
                blake3: blake3::hash(text.as_bytes()).to_hex().to_string(),
                executable: false,
                link: Some(text),
            });
        } else if kind.is_dir() {
            walk(root, &path, files)?;
        } else {
            let metadata = entry.metadata()?;
            files.push(FileEntry {
                path: relative,
                size: metadata.len(),
                blake3: hash_file(&path)?,
                executable: is_executable(&metadata),
                link: None,
            });
        }
    }
    Ok(())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn join(root: &Path, path: &str) -> PathBuf {
    let mut joined = root.to_path_buf();
    joined.extend(
        path.split('/')
            .filter(|part| !part.is_empty() && *part != ".." && *part != "."),
    );
    joined
}

#[cfg(unix)]
fn is_executable(metadata: &asterune_platform::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &asterune_platform::fs::Metadata) -> bool {
    false
}

pub fn set_executable(path: &Path, executable: bool) -> io::Result<()> {
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        asterune_platform::fs::set_permissions(
            path,
            asterune_platform::fs::Permissions::from_mode(0o755),
        )?;
    }
    let _ = (path, executable);
    Ok(())
}

pub fn write_link(path: &Path, target: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, path)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, target);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "links are only written on Unix",
        ))
    }
}
