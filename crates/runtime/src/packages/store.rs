use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::PackageError;
use super::manifest::PackageName;

static LOCATE_BUNDLED: OnceLock<fn() -> Option<PathBuf>> = OnceLock::new();

pub fn locate_bundled_with(locate: fn() -> Option<PathBuf>) {
    let _ = LOCATE_BUNDLED.set(locate);
}

pub fn bundled_root() -> PathBuf {
    #[cfg(test)]
    if let Some(root) = super::tests::package_root() {
        return root.join("bundled");
    }
    if let Some(path) = asterune_env::BUNDLED_PACKAGES.path() {
        return path;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(installed) = installed_root(&exe)
    {
        return installed;
    }
    if let Some(located) = LOCATE_BUNDLED.get().and_then(|locate| locate()) {
        return located;
    }
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/packages"
    ))
}

pub(super) fn installed_root(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let beside = dir.join("packages");
    if asterune_platform::fs::is_dir(&beside) {
        return Some(beside);
    }
    let shared = dir.parent()?.join("share/asterune/packages");
    asterune_platform::fs::is_dir(&shared).then_some(shared)
}

pub fn bundled_dir(name: &PackageName) -> PathBuf {
    bundled_root().join(&name.scope).join(&name.name)
}

pub fn bundled_names() -> Vec<PackageName> {
    let mut out = Vec::new();
    let Ok(scopes) = asterune_platform::fs::read_dir(bundled_root()) else {
        return out;
    };
    for scope in scopes.flatten() {
        let Ok(packages) = asterune_platform::fs::read_dir(scope.path()) else {
            continue;
        };
        for package in packages.flatten() {
            if asterune_platform::fs::is_file(package.path().join(super::manifest::PACKAGE_FILE))
                && let Ok(name) = PackageName::parse(&format!(
                    "@{}/{}",
                    scope.file_name().to_string_lossy(),
                    package.file_name().to_string_lossy()
                ))
            {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

pub fn cache_root() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(root) = super::tests::package_root() {
        return Some(root.join("cache"));
    }
    asterune_env::package_cache_root()
}

pub fn cached(hash: &str) -> Option<PathBuf> {
    let digest = hash.strip_prefix("blake3:")?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let dir = cache_root()?.join(hash_dir(hash));
    asterune_platform::fs::is_file(dir.join(super::manifest::PACKAGE_FILE)).then_some(dir)
}

fn hash_dir(hash: &str) -> String {
    hash.replace(':', "-")
}

pub fn content_hash(root: &Path) -> Result<String, PackageError> {
    let mut files = Vec::new();
    collect(root, root, &mut files)?;
    files.sort();
    let mut hasher = blake3::Hasher::new();
    for relative in &files {
        let bytes = asterune_platform::fs::read(root.join(relative)).map_err(|error| {
            PackageError::new(format!("{}: {error}", root.join(relative).display()))
        })?;
        hasher.update(relative.as_bytes());
        hasher.update(&[0]);
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(format!("blake3:{}", hasher.finalize().to_hex()))
}

const SKIPPED: &[&str] = &[".git", "target", ".asterune"];

fn collect(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), PackageError> {
    let entries = asterune_platform::fs::read_dir(dir)
        .map_err(|error| PackageError::new(format!("{}: {error}", dir.display())))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIPPED.contains(&name.as_str()) {
            continue;
        }
        if asterune_platform::fs::is_dir(&path) {
            collect(root, &path, out)?;
        } else if asterune_platform::fs::is_file(&path) {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn git(args: &[&str], dir: Option<&Path>) -> Result<String, PackageError> {
    let mut command = Command::new("git");
    if let Some(dir) = dir {
        command.arg("-C").arg(dir);
    }
    let output = command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| PackageError::new(format!("git could not run: {error}")))?;
    if !output.status.success() {
        return Err(PackageError::new(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn not_an_option(what: &str, value: &str) -> Result<(), PackageError> {
    if value.is_empty() || value.starts_with('-') {
        return Err(PackageError::new(format!(
            "{value:?} is not a {what} a package can come from"
        )));
    }
    Ok(())
}

pub fn version_tags(url: &str) -> Result<Vec<(semver::Version, String)>, PackageError> {
    not_an_option("repository", url)?;
    let listing = git(&["ls-remote", "--tags", "--refs", "--", url], None)?;
    let mut out: Vec<(semver::Version, String)> = listing
        .lines()
        .filter_map(|line| {
            line.split_once("refs/tags/")
                .map(|(_, tag)| tag.trim().to_owned())
        })
        .filter_map(|tag| {
            semver::Version::parse(tag.strip_prefix('v').unwrap_or(&tag))
                .ok()
                .map(|version| (version, tag))
        })
        .collect();
    out.sort();
    Ok(out)
}

pub fn fetch_git(
    url: &str,
    reference: &str,
    expected: Option<&str>,
) -> Result<(String, String, PathBuf), PackageError> {
    if let Some(hash) = expected
        && let Some(dir) = cached(hash)
    {
        return Ok((reference.to_owned(), hash.to_owned(), dir));
    }
    not_an_option("repository", url)?;
    not_an_option("tag or commit", reference)?;
    let root = cache_root()
        .ok_or_else(|| PackageError::new("no cache folder: set ASTERUNE_PACKAGE_CACHE"))?;
    asterune_platform::fs::create_dir_all(&root)
        .map_err(|error| PackageError::new(format!("{}: {error}", root.display())))?;
    let scratch = root.join(format!(
        ".fetch-{}-{}",
        asterune_platform::process_id(),
        unique()
    ));
    let _ = asterune_platform::fs::remove_dir_all(&scratch);
    let scratch_text = scratch.to_string_lossy().into_owned();
    let result = (|| {
        git(
            &[
                "clone",
                "--quiet",
                "--no-checkout",
                "--config",
                "core.symlinks=false",
                "--",
                url,
                &scratch_text,
            ],
            None,
        )?;
        git(
            &[
                "-c",
                "advice.detachedHead=false",
                "checkout",
                "--quiet",
                reference,
                "--",
            ],
            Some(&scratch),
        )?;
        let commit = git(&["rev-parse", "HEAD"], Some(&scratch))?
            .trim()
            .to_owned();
        let _ = asterune_platform::fs::remove_dir_all(scratch.join(".git"));
        let hash = content_hash(&scratch)?;
        if let Some(expected) = expected
            && expected != hash
        {
            return Err(PackageError::new(format!(
                "{url} at {reference} holds {hash}, not the locked {expected}: its history was rewritten"
            )));
        }
        let dir = root.join(hash_dir(&hash));
        if asterune_platform::fs::is_dir(&dir) {
            let _ = asterune_platform::fs::remove_dir_all(&scratch);
        } else {
            asterune_platform::fs::rename(&scratch, &dir)
                .map_err(|error| PackageError::new(format!("{}: {error}", dir.display())))?;
        }
        Ok((commit, hash, dir))
    })();
    if result.is_err() {
        let _ = asterune_platform::fs::remove_dir_all(&scratch);
    }
    result
}

fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
