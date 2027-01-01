use asterune_platform::time::{Duration, SystemTime};
use std::path::{Path, PathBuf};

use crate::schema::Report;

const MAX_FILES: usize = 256;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Clone, Debug)]
pub struct Outbox {
    directory: PathBuf,
}

impl Outbox {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn put(&self, report: &Report) -> std::io::Result<PathBuf> {
        asterune_platform::fs::create_dir_all(&self.directory)?;
        let millis = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or_default();
        let name = format!(
            "{millis:015}-{}-{}.json",
            report.kind(),
            file_safe(report.id())
        );
        let path = self.directory.join(name);
        let temporary = path.with_extension("json.part");
        let bytes = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
        asterune_platform::fs::write(&temporary, bytes)?;
        asterune_platform::fs::rename(&temporary, &path)?;
        self.trim();
        Ok(path)
    }

    /// Oldest first.
    pub fn list(&self) -> Vec<PathBuf> {
        let Ok(entries) = asterune_platform::fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        files.sort();
        files
    }

    pub fn retain(&self, keep: impl Fn(&str) -> bool) {
        for path in self.list() {
            let kind = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.split('-').nth(1))
                .unwrap_or_default();
            if !keep(kind) {
                let _ = asterune_platform::fs::remove_file(path);
            }
        }
    }

    pub fn clear(&self) {
        let _ = asterune_platform::fs::remove_dir_all(&self.directory);
    }

    pub fn trim(&self) {
        let files = self.list();
        let now = SystemTime::now();
        let mut kept: Vec<(PathBuf, u64)> = Vec::new();
        for path in files {
            let Ok(metadata) = asterune_platform::fs::metadata(&path) else {
                continue;
            };
            let old = metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > MAX_AGE);
            if old {
                let _ = asterune_platform::fs::remove_file(&path);
            } else {
                kept.push((path, metadata.len()));
            }
        }
        let mut bytes: u64 = kept.iter().map(|(_, size)| size).sum();
        let mut count = kept.len();
        for (path, size) in kept {
            if count <= MAX_FILES && bytes <= MAX_BYTES {
                break;
            }
            let _ = asterune_platform::fs::remove_file(&path);
            count -= 1;
            bytes = bytes.saturating_sub(size);
        }
    }
}

pub fn forget(directory: &Path, install: &str) {
    if install.is_empty() {
        return;
    }
    let mut ids = forgotten(directory);
    if !ids.iter().any(|id| id == install) {
        ids.push(install.to_owned());
        write_forgotten(directory, &ids);
    }
}

pub fn forgotten(directory: &Path) -> Vec<String> {
    asterune_platform::fs::read_to_string(directory.join("forget"))
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn write_forgotten(directory: &Path, ids: &[String]) {
    let path = directory.join("forget");
    if ids.is_empty() {
        let _ = asterune_platform::fs::remove_file(path);
    } else {
        let _ = asterune_platform::fs::create_dir_all(directory);
        let _ = asterune_platform::fs::write(path, ids.join("\n") + "\n");
    }
}

fn file_safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}
