use std::io;
use std::path::{Path, PathBuf};

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    asterune_platform::fs::canonicalize(path).map(simplified)
}

pub fn simplified(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        windows::simplified(&path).unwrap_or(path)
    }
    #[cfg(not(windows))]
    {
        path
    }
}

pub fn native(path: &Path) -> PathBuf {
    let path = simplified(path.to_path_buf());
    if cfg!(windows) {
        path.components().collect()
    } else {
        path
    }
}

pub fn from_file_url(url: &str) -> Option<&str> {
    let path = url.strip_prefix("file://")?;
    if cfg!(windows)
        && let Some(drive) = path.strip_prefix('/')
        && drive.as_bytes().get(1) == Some(&b':')
    {
        return Some(drive);
    }
    Some(path)
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::path::{Component, Path, PathBuf, Prefix};

    const MAX_PATH: usize = 260;

    pub(super) fn simplified(path: &Path) -> Option<PathBuf> {
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return None;
        };
        let mut plain = match prefix.kind() {
            Prefix::VerbatimDisk(drive) => OsString::from(format!("{}:\\", drive as char)),
            Prefix::VerbatimUNC(server, share) => {
                let mut plain = OsString::from(r"\\");
                plain.push(server);
                plain.push(r"\");
                plain.push(share);
                plain.push(r"\");
                plain
            }
            _ => return None,
        };
        let mut first = true;
        for component in components {
            match component {
                Component::RootDir => continue,
                Component::Normal(name) if ordinary(name.to_str()?) => {
                    if !first {
                        plain.push(r"\");
                    }
                    plain.push(name);
                    first = false;
                }
                _ => return None,
            }
        }
        (plain.len() < MAX_PATH).then(|| PathBuf::from(plain))
    }

    fn ordinary(name: &str) -> bool {
        if name.ends_with(['.', ' ']) || name.contains(['/', ':']) {
            return false;
        }
        let stem = name.split('.').next().unwrap_or(name).trim_end();
        let named = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .iter()
            .any(|device| stem.eq_ignore_ascii_case(device));
        let mut chars = stem.chars();
        let kind: String = chars.by_ref().take(3).collect();
        let number: Vec<char> = chars.collect();
        let numbered = (kind.eq_ignore_ascii_case("COM") || kind.eq_ignore_ascii_case("LPT"))
            && matches!(number[..], ['0'..='9' | '¹' | '²' | '³']);
        !named && !numbered
    }
}

#[cfg(test)]
mod tests;
