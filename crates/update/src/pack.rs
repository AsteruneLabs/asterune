//! Delta packs: what turns one build's files into the next's.
//!
//! A folder pack (a directory install's `app-<version>/`, or a macOS `.app`)
//! holds every file that changed, each as a zstd patch against the old copy
//! (`zstd --patch-from`) or, when there was none or the patch came out
//! larger, the whole file compressed. Files it does not hold are copied from
//! the old folder. Every file written is checked against the new build's
//! `files.json`, so a pack can only produce exactly that build.
//!
//! A single-file pack (the AppImage) is one patch stream; its result is
//! checked against the full artifact's sha256 in the manifest.
//!
//! ```text
//! "ASTPACK1" · u32 LE header length · header JSON · payloads
//! ```

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::Path;

use asterune_version::Version;
use serde::{Deserialize, Serialize};

use crate::files::{self, FileList};

const MAGIC: &[u8; 8] = b"ASTPACK1";
const LEVEL: i32 = 19;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub from: Version,
    pub to: Version,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub op: Op,
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Patch,
    Full,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn window_log(size: u64) -> u32 {
    (64 - size.max(1 << 20).leading_zeros()).clamp(20, 31)
}

pub fn patch(reference: &[u8], new: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = zstd::stream::Encoder::with_ref_prefix(&mut out, LEVEL, reference)?;
    encoder.window_log(window_log(reference.len().max(new.len()) as u64))?;
    encoder.long_distance_matching(true)?;
    encoder.include_checksum(true)?;
    encoder.set_pledged_src_size(Some(new.len() as u64))?;
    encoder.write_all(new)?;
    encoder.finish()?;
    Ok(out)
}

pub fn unpatch(reference: &[u8], patch: &[u8], expected_size: u64) -> io::Result<Vec<u8>> {
    let mut decoder = zstd::stream::Decoder::with_ref_prefix(patch, reference)?;
    decoder.window_log_max(31)?;
    let mut out = Vec::with_capacity(expected_size as usize);
    decoder.take(expected_size + 1).read_to_end(&mut out)?;
    if out.len() as u64 != expected_size {
        return Err(invalid("a patch made a file of the wrong size"));
    }
    Ok(out)
}

fn compress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), LEVEL)?;
    encoder.window_log(window_log(data.len() as u64))?;
    encoder.long_distance_matching(true)?;
    encoder.include_checksum(true)?;
    encoder.write_all(data)?;
    encoder.finish()
}

fn decompress(data: &[u8], expected_size: u64) -> io::Result<Vec<u8>> {
    let mut decoder = zstd::stream::Decoder::new(data)?;
    decoder.window_log_max(31)?;
    let mut out = Vec::with_capacity(expected_size as usize);
    decoder.take(expected_size + 1).read_to_end(&mut out)?;
    if out.len() as u64 != expected_size {
        return Err(invalid("a file came out the wrong size"));
    }
    Ok(out)
}

pub fn make(
    old_root: &Path,
    old: &FileList,
    new_root: &Path,
    new: &FileList,
    out: &mut impl Write,
) -> io::Result<usize> {
    let mut entries = Vec::new();
    let mut payloads = Vec::new();
    for file in &new.files {
        if file.link.is_some() {
            continue;
        }
        let before = old.get(&file.path);
        if before.is_some_and(|before| before.blake3 == file.blake3 && before.link.is_none()) {
            continue;
        }
        let data = asterune_platform::fs::read(files::join(new_root, &file.path))?;
        let full = compress(&data)?;
        let (op, bytes) = match before.filter(|before| before.link.is_none()) {
            Some(_) => {
                let reference = asterune_platform::fs::read(files::join(old_root, &file.path))?;
                let patched = patch(&reference, &data)?;
                if patched.len() < full.len() {
                    (Op::Patch, patched)
                } else {
                    (Op::Full, full)
                }
            }
            None => (Op::Full, full),
        };
        entries.push(Entry {
            path: file.path.clone(),
            op,
            offset: payloads.len() as u64,
            length: bytes.len() as u64,
        });
        payloads.extend_from_slice(&bytes);
    }
    let header = Header {
        from: old.version,
        to: new.version,
        entries,
    };
    let json = serde_json::to_vec(&header).map_err(io::Error::other)?;
    out.write_all(MAGIC)?;
    out.write_all(&(json.len() as u32).to_le_bytes())?;
    out.write_all(&json)?;
    out.write_all(&payloads)?;
    Ok(header.entries.len())
}

pub fn header(pack: &[u8]) -> io::Result<(Header, usize)> {
    if pack.len() < 12 || &pack[..8] != MAGIC {
        return Err(invalid("not a delta pack"));
    }
    let length = u32::from_le_bytes(pack[8..12].try_into().unwrap()) as usize;
    let end = 12usize
        .checked_add(length)
        .filter(|end| *end <= pack.len())
        .ok_or_else(|| invalid("a delta pack's header runs past its end"))?;
    let header: Header =
        serde_json::from_slice(&pack[12..end]).map_err(|error| invalid(error.to_string()))?;
    Ok((header, end))
}

/// Builds `new` at `out_root` (which must not exist) from the folder at
/// `old_root` and `pack`. Every file is checked against `new`; on any
/// mismatch it fails and the caller falls back to the full download.
pub fn apply(old_root: &Path, pack: &[u8], new: &FileList, out_root: &Path) -> io::Result<()> {
    let (header, start) = header(pack)?;
    if header.to != new.version {
        return Err(invalid(format!(
            "the pack makes {}, not {}",
            header.to, new.version
        )));
    }
    let entries: BTreeMap<&str, &Entry> = header
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    asterune_platform::fs::create_dir_all(out_root)?;
    for file in &new.files {
        let destination = files::join(out_root, &file.path);
        if let Some(parent) = destination.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        if let Some(target) = &file.link {
            files::write_link(&destination, target)?;
            continue;
        }
        let data = match entries.get(file.path.as_str()) {
            Some(entry) => {
                let from = start as u64 + entry.offset;
                let to = from + entry.length;
                if to > pack.len() as u64 {
                    return Err(invalid("a delta pack's entry runs past its end"));
                }
                let bytes = &pack[from as usize..to as usize];
                match entry.op {
                    Op::Full => decompress(bytes, file.size)?,
                    Op::Patch => {
                        let reference =
                            asterune_platform::fs::read(files::join(old_root, &file.path))?;
                        unpatch(&reference, bytes, file.size)?
                    }
                }
            }
            None => asterune_platform::fs::read(files::join(old_root, &file.path))?,
        };
        if blake3::hash(&data).to_hex().as_str() != file.blake3 {
            return Err(invalid(format!(
                "{} did not come out as the build has it",
                file.path
            )));
        }
        asterune_platform::fs::write(&destination, &data)?;
        files::set_executable(&destination, file.executable)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(root: &Path, files: &[(&str, &[u8])]) {
        for (path, data) in files {
            let path = files::join(root, path);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, data).unwrap();
        }
    }

    #[test]
    fn pack_updates_existing_folder() {
        let scratch = asterune_platform::fs::temp_dir()
            .join(format!("asterune-pack-{}", asterune_platform::process_id()));
        let _ = asterune_platform::fs::remove_dir_all(&scratch);
        let (old_root, new_root, out_root) = (
            scratch.join("old"),
            scratch.join("new"),
            scratch.join("out"),
        );
        let big: Vec<u8> = (0..400_000u32)
            .flat_map(|n| n.wrapping_mul(2654435761).to_le_bytes())
            .collect();
        let mut changed = big.clone();
        changed[1000..1100].fill(7);
        tree(
            &old_root,
            &[
                ("bin/studio", &big),
                ("same.txt", b"same"),
                ("gone.txt", b"gone"),
            ],
        );
        tree(
            &new_root,
            &[
                ("bin/studio", &changed),
                ("same.txt", b"same"),
                ("new/added.txt", b"added"),
            ],
        );
        let v1 = Version::parse("26.1.1").unwrap();
        let v2 = Version::parse("26.1.2").unwrap();
        let old = files::scan(&old_root, v1, "linux-x86_64").unwrap();
        let new = files::scan(&new_root, v2, "linux-x86_64").unwrap();
        let mut pack = Vec::new();
        assert_eq!(
            make(&old_root, &old, &new_root, &new, &mut pack).unwrap(),
            2
        );
        assert!(pack.len() < 20_000, "{}", pack.len());
        apply(&old_root, &pack, &new, &out_root).unwrap();
        assert_eq!(files::scan(&out_root, v2, "linux-x86_64").unwrap(), new);
        asterune_platform::fs::write(old_root.join("same.txt"), b"edited").unwrap();
        let _ = asterune_platform::fs::remove_dir_all(&out_root);
        assert!(apply(&old_root, &pack, &new, &out_root).is_err());
        let _ = asterune_platform::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn single_file_patch_round_trips() {
        let old: Vec<u8> = (0..100_000u32).flat_map(|n| n.to_le_bytes()).collect();
        let mut new = old.clone();
        new.extend_from_slice(b"tail");
        let patched = patch(&old, &new).unwrap();
        assert!(patched.len() < 1000);
        assert_eq!(unpatch(&old, &patched, new.len() as u64).unwrap(), new);
        assert!(unpatch(&old, &patched, new.len() as u64 - 1).is_err());
    }
}
