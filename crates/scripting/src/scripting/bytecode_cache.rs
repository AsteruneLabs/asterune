use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const KEPT: usize = 32;

pub(crate) fn folder(options: &str) -> Option<PathBuf> {
    static ROOT: std::sync::OnceLock<Option<(PathBuf, u64)>> = std::sync::OnceLock::new();
    let (root, executable) = ROOT
        .get_or_init(|| {
            if asterune_env::ASTRA_CACHE.toggle() == Some(false) {
                return None;
            }
            Some((
                asterune_fs::cache::dir("astra-bytecode"),
                asterune_fs::cache::executable_key()?,
            ))
        })
        .as_ref()?;
    let mut hasher = std::hash::DefaultHasher::new();
    executable.hash(&mut hasher);
    options.hash(&mut hasher);
    let folder = root.join(format!("{:016x}", hasher.finish()));
    if !asterune_platform::fs::is_dir(&folder) {
        asterune_platform::fs::create_dir_all(&folder).ok()?;
        asterune_fs::cache::prune(root, &folder, KEPT);
    }
    Some(folder)
}

pub(crate) fn compile<E>(
    folder: Option<&Path>,
    source: &str,
    compile: impl FnOnce(&str) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, E> {
    let Some(folder) = folder else {
        return compile(source);
    };
    let file = folder.join(name(source));
    if let Ok(bytecode) = asterune_platform::fs::read(&file)
        && !bytecode.is_empty()
    {
        return Ok(bytecode);
    }
    compile_and_store(&file, source, compile)
}

pub(crate) fn read_cached(folder: &Path, source: &str) -> (PathBuf, Option<Vec<u8>>) {
    let file = folder.join(name(source));
    let hit = asterune_platform::fs::read(&file)
        .ok()
        .filter(|bytecode| !bytecode.is_empty());
    (file, hit)
}

pub(crate) fn compile_and_store<E>(
    file: &Path,
    source: &str,
    compile: impl FnOnce(&str) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, E> {
    let bytecode = compile(source)?;
    let _ = asterune_fs::atomic::Options::default()
        .sync(false)
        .write(file, &bytecode);
    Ok(bytecode)
}

fn name(source: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(source.as_bytes());
    let mut out = [0u8; 64];
    for (i, &byte) in digest.iter().enumerate() {
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    // SAFETY: `HEX` contains only ASCII bytes.
    unsafe { String::from_utf8_unchecked(out.to_vec()) }
}
