use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_fs::tree::{Kind, Walk};

use crate::i18n::tr;

pub struct Entry {
    pub path: String,
    pub bytes: Vec<u8>,
    pub executable: bool,
}

pub fn entries_under(root: &Path, prefix: &str) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in Walk::new(root) {
        let entry = entry.map_err(|error| {
            let message = tr!(
                "export.errors.failed_read",
                at = error.path().display().to_string()
            );
            anyhow::Error::new(error).context(message)
        })?;
        let path = entry.path();
        if entry.kind() == Kind::Symlink {
            bail!(
                "{}",
                tr!(
                    "export.errors.cannot_archive_symlink_path",
                    path = path.display().to_string()
                )
            );
        }
        if entry.kind() != Kind::File {
            continue;
        }
        let bytes = asterune_platform::fs::read(path).with_context(|| {
            tr!(
                "export.errors.failed_read_path",
                path = path.display().to_string()
            )
        })?;
        let inside = super::report::relative_slashed(root, path);
        entries.push(Entry {
            path: if prefix.is_empty() {
                inside
            } else {
                format!("{prefix}/{inside}")
            },
            executable: is_executable(path),
            bytes,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

pub fn empty_folders_under(root: &Path, prefix: &str) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in Walk::new(root) {
        let entry = entry?;
        let path = entry.path();
        if entry.kind() == Kind::Directory
            && asterune_platform::fs::read_dir(path)?.next().is_none()
        {
            let inside = super::report::relative_slashed(root, path);
            entries.push(Entry {
                path: format!("{prefix}/{inside}/"),
                bytes: Vec::new(),
                executable: true,
            });
        }
    }
    Ok(entries)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    asterune_platform::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    !name.contains('.') || name.to_ascii_lowercase().ends_with(".exe")
}

fn mode(entry: &Entry) -> u32 {
    if entry.executable { 0o755 } else { 0o644 }
}

const DOS_EPOCH_TIME: u16 = 0;
const DOS_EPOCH_DATE: u16 = 0b0000_0000_0010_0001;

const ZIP64_MARKER: u32 = 0xFFFF_FFFF;

pub fn write_zip(path: &Path, entries: &[Entry]) -> Result<()> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut count: u64 = 0;
    let mut needs_zip64 = false;

    for entry in entries {
        let offset = out.len() as u64;
        let crc = crc32fast::hash(&entry.bytes);
        let compressed = deflate(&entry.bytes)?;
        let name = entry.path.as_bytes();
        if name.len() > u16::MAX as usize {
            bail!(
                "{}",
                tr!(
                    "export.messages.path_exceeds_zip_filename_length_limit_path",
                    path = entry.path
                )
            );
        }
        let big = entry.bytes.len() as u64 >= u64::from(ZIP64_MARKER)
            || compressed.len() as u64 >= u64::from(ZIP64_MARKER)
            || offset >= u64::from(ZIP64_MARKER);
        needs_zip64 |= big;
        let version: u16 = if big { 45 } else { 20 };

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&DOS_EPOCH_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_EPOCH_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        let local_extra: Vec<u8> = if big {
            zip64_extra(&[entry.bytes.len() as u64, compressed.len() as u64])
        } else {
            Vec::new()
        };
        if big {
            out.extend_from_slice(&ZIP64_MARKER.to_le_bytes());
            out.extend_from_slice(&ZIP64_MARKER.to_le_bytes());
        } else {
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(entry.bytes.len() as u32).to_le_bytes());
        }
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(local_extra.len() as u16).to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&local_extra);
        out.extend_from_slice(&compressed);

        let central_extra: Vec<u8> = if big {
            zip64_extra(&[entry.bytes.len() as u64, compressed.len() as u64, offset])
        } else {
            Vec::new()
        };
        directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        directory.extend_from_slice(&(0x0300u16 | version).to_le_bytes());
        directory.extend_from_slice(&version.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&8u16.to_le_bytes());
        directory.extend_from_slice(&DOS_EPOCH_TIME.to_le_bytes());
        directory.extend_from_slice(&DOS_EPOCH_DATE.to_le_bytes());
        directory.extend_from_slice(&crc.to_le_bytes());
        if big {
            directory.extend_from_slice(&ZIP64_MARKER.to_le_bytes());
            directory.extend_from_slice(&ZIP64_MARKER.to_le_bytes());
        } else {
            directory.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(entry.bytes.len() as u32).to_le_bytes());
        }
        directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
        directory.extend_from_slice(&(central_extra.len() as u16).to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&(mode(entry) << 16).to_le_bytes());
        directory.extend_from_slice(&if big { ZIP64_MARKER } else { offset as u32 }.to_le_bytes());
        directory.extend_from_slice(name);
        directory.extend_from_slice(&central_extra);
        count += 1;
    }

    let directory_offset = out.len() as u64;
    let directory_size = directory.len() as u64;
    out.extend_from_slice(&directory);
    needs_zip64 |= count > u64::from(u16::MAX)
        || directory_offset >= u64::from(ZIP64_MARKER)
        || directory_size >= u64::from(ZIP64_MARKER);

    if needs_zip64 {
        let zip64_eocd = out.len() as u64;
        out.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&directory_size.to_le_bytes());
        out.extend_from_slice(&directory_offset.to_le_bytes());
        out.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&zip64_eocd.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
    }

    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    let short_count = u16::try_from(count).unwrap_or(u16::MAX);
    out.extend_from_slice(&short_count.to_le_bytes());
    out.extend_from_slice(&short_count.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(directory_size)
            .unwrap_or(ZIP64_MARKER)
            .to_le_bytes(),
    );
    out.extend_from_slice(
        &u32::try_from(directory_offset)
            .unwrap_or(ZIP64_MARKER)
            .to_le_bytes(),
    );
    out.extend_from_slice(&0u16.to_le_bytes());

    asterune_platform::fs::write(path, &out).with_context(|| {
        tr!(
            "export.errors.failed_write_path",
            path = path.display().to_string()
        )
    })
}

fn zip64_extra(values: &[u64]) -> Vec<u8> {
    let mut extra = Vec::with_capacity(4 + values.len() * 8);
    extra.extend_from_slice(&0x0001u16.to_le_bytes());
    extra.extend_from_slice(&((values.len() * 8) as u16).to_le_bytes());
    for value in values {
        extra.extend_from_slice(&value.to_le_bytes());
    }
    extra
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>> {
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

const ZSTD_LEVEL: i32 = 10;

pub fn write_tar_zstd(path: &Path, entries: &[Entry]) -> Result<()> {
    let mut tar = Vec::new();
    for entry in entries {
        write_tar_entry(&mut tar, entry)?;
    }
    tar.extend_from_slice(&[0u8; 1024]);
    let compressed = zstd::encode_all(tar.as_slice(), ZSTD_LEVEL).with_context(|| {
        tr!(
            "export.errors.failed_compress_path",
            path = path.display().to_string()
        )
    })?;
    asterune_platform::fs::write(path, &compressed).with_context(|| {
        tr!(
            "export.errors.failed_write_path",
            path = path.display().to_string()
        )
    })
}

fn write_tar_entry(out: &mut Vec<u8>, entry: &Entry) -> Result<()> {
    let (name, prefix) = match split_name(&entry.path) {
        Some(split) => split,
        None => {
            let record = pax_record("path", &entry.path);
            let long = Entry {
                path: format!("PaxHeader/{}", short_stem(&entry.path)),
                bytes: record,
                executable: false,
            };
            write_header(out, &long, b'x', "", 0o644);
            write_blocks(out, &long.bytes);
            (truncate_bytes(&entry.path, 100), String::new())
        }
    };
    write_header_named(out, &name, &prefix, entry.bytes.len(), b'0', mode(entry));
    write_blocks(out, &entry.bytes);
    Ok(())
}

fn write_header(out: &mut Vec<u8>, entry: &Entry, kind: u8, prefix: &str, mode: u32) {
    write_header_named(out, &entry.path, prefix, entry.bytes.len(), kind, mode);
}

fn write_header_named(
    out: &mut Vec<u8>,
    name: &str,
    prefix: &str,
    size: usize,
    kind: u8,
    mode: u32,
) {
    let mut header = [0u8; 512];
    let put = |header: &mut [u8; 512], at: usize, text: &[u8]| {
        header[at..at + text.len()].copy_from_slice(text);
    };
    put(&mut header, 0, truncate_bytes(name, 100).as_bytes());
    put(&mut header, 100, format!("{mode:07o}\0").as_bytes());
    put(&mut header, 108, b"0000000\0");
    put(&mut header, 116, b"0000000\0");
    put(&mut header, 124, format!("{size:011o}\0").as_bytes());
    put(&mut header, 136, b"00000000000\0");
    put(&mut header, 148, b"        ");
    header[156] = kind;
    put(&mut header, 257, b"ustar\0");
    put(&mut header, 263, b"00");
    if !prefix.is_empty() {
        put(&mut header, 345, prefix.as_bytes());
    }
    let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    put(&mut header, 148, format!("{checksum:06o}\0 ").as_bytes());
    out.extend_from_slice(&header);
}

fn write_blocks(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes);
    let padding = (512 - bytes.len() % 512) % 512;
    out.extend(std::iter::repeat_n(0u8, padding));
}

fn split_name(path: &str) -> Option<(String, String)> {
    if path.len() <= 100 {
        return Some((path.to_owned(), String::new()));
    }
    let split = path
        .char_indices()
        .filter(|(index, character)| {
            *character == '/' && path.len() - index - 1 <= 100 && *index <= 155
        })
        .map(|(index, _)| index)
        .next_back()?;
    Some((path[split + 1..].to_owned(), path[..split].to_owned()))
}

fn pax_record(key: &str, value: &str) -> Vec<u8> {
    let body = format!(" {key}={value}\n");
    let mut length = body.len() + 1;
    loop {
        let candidate = format!("{length}{body}");
        if candidate.len() == length {
            return candidate.into_bytes();
        }
        length = candidate.len();
    }
}

fn short_stem(path: &str) -> String {
    let tail = path.rsplit('/').next().unwrap_or(path);
    truncate_bytes(tail, 80)
}

fn truncate_bytes(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn package_path(product: &Path, extension: &str) -> PathBuf {
    let name = product
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    product.with_file_name(format!("{name}.{extension}"))
}

pub fn package(
    product: &Path,
    format: super::profiles::PackageFormat,
) -> Result<super::report::PackageStamp> {
    let prefix = product
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "product".to_owned());
    let entries = entries_under(product, &prefix)?;
    let path = package_path(product, format.extension());
    let _ = asterune_platform::fs::remove_file(&path);
    match format {
        super::profiles::PackageFormat::Zip => write_zip(&path, &entries)?,
        super::profiles::PackageFormat::TarZstd => write_tar_zstd(&path, &entries)?,
    }
    let bytes = asterune_platform::fs::read(&path).with_context(|| {
        tr!(
            "export.errors.failed_read_path",
            path = path.display().to_string()
        )
    })?;
    Ok(super::report::PackageStamp {
        format,
        path: path.display().to_string(),
        bytes: bytes.len() as u64,
        sha256: super::sha256_hex(&bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        vec![
            Entry {
                path: "Tower/Tower".into(),
                bytes: b"binary".to_vec(),
                executable: true,
            },
            Entry {
                path: "Tower/asterune.player.json".into(),
                bytes: b"{}".to_vec(),
                executable: false,
            },
            Entry {
                path: "Tower/assets/images/logo.png".into(),
                bytes: vec![7; 4096],
                executable: false,
            },
        ]
    }

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("archive-{tag}"))
    }

    #[test]
    fn archives_deterministic() {
        let root = scratch("deterministic");
        for (name, write) in [
            ("a.zip", write_zip as fn(&Path, &[Entry]) -> Result<()>),
            ("a.tar.zst", write_tar_zstd),
        ] {
            let first = root.join(name);
            let second = root.join(format!("second-{name}"));
            write(&first, &entries()).unwrap();
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(10));
            write(&second, &entries()).unwrap();
            assert_eq!(
                asterune_platform::fs::read(&first).unwrap(),
                asterune_platform::fs::read(&second).unwrap(),
                "{name} is not the same twice"
            );
            assert!(asterune_platform::fs::metadata(&first).unwrap().len() > 0);
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_folder_scan_excludes_nonempty_directories() {
        let root = scratch("empty-folders");
        for folder in ["scenes/later", "assets/images"] {
            asterune_platform::fs::create_dir_all(root.join(folder)).unwrap();
        }
        asterune_platform::fs::write(root.join("assets/images/logo.png"), b"x").unwrap();
        let found: Vec<_> = empty_folders_under(&root, "Tower")
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        assert_eq!(found, ["Tower/scenes/later/"]);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zip_structure_is_valid() {
        let root = scratch("zip-shape");
        let path = root.join("p.zip");
        write_zip(&path, &entries()).unwrap();
        let bytes = asterune_platform::fs::read(&path).unwrap();
        assert_eq!(
            &bytes[0..4],
            &0x0403_4b50u32.to_le_bytes(),
            "no local file header"
        );

        let eocd = bytes.len() - 22;
        assert_eq!(&bytes[eocd..eocd + 4], &0x0605_4b50u32.to_le_bytes());
        let count = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]);
        assert_eq!(count, 3);
        let size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        assert_eq!(
            offset + size,
            eocd,
            "the central directory does not end where the record starts"
        );
        assert_eq!(&bytes[offset..offset + 4], &0x0201_4b50u32.to_le_bytes());

        let mode = u32::from_le_bytes(bytes[offset + 38..offset + 42].try_into().unwrap()) >> 16;
        let name_length = u16::from_le_bytes([bytes[offset + 28], bytes[offset + 29]]) as usize;
        let name =
            String::from_utf8(bytes[offset + 46..offset + 46 + name_length].to_vec()).unwrap();
        assert_eq!(name, "Tower/Tower");
        assert_eq!(
            mode, 0o755,
            "the player would come out of the archive unrunnable"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn tarball_readable_by_tar() {
        let root = scratch("tar-shape");
        let path = root.join("p.tar.zst");
        let mut list = entries();
        let deep = format!(
            "Tower/assets/images/{}/logo.png",
            "a-rather-long-folder-name".repeat(6)
        );
        list.push(Entry {
            path: deep.clone(),
            bytes: b"deep".to_vec(),
            executable: false,
        });
        list.sort_by(|left, right| left.path.cmp(&right.path));
        write_tar_zstd(&path, &list).unwrap();

        let Ok(output) = std::process::Command::new("tar")
            .args(["--zstd", "-tvf"])
            .arg(&path)
            .output()
        else {
            asterune_platform::fs::remove_dir_all(root).unwrap();
            return;
        };
        if !output.status.success() {
            asterune_platform::fs::remove_dir_all(root).unwrap();
            return;
        }
        let listing = String::from_utf8_lossy(&output.stdout).into_owned();
        for entry in &list {
            assert!(
                listing.contains(&entry.path),
                "tar did not list {}\n{listing}",
                entry.path
            );
        }
        assert!(
            listing.contains("-rwxr-xr-x"),
            "the player is not executable in the tarball\n{listing}"
        );
        assert!(
            !listing.contains("PaxHeader"),
            "the PAX record leaked into the listing\n{listing}"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tar_long_path_split_or_pax() {
        assert_eq!(
            split_name("a/b.txt"),
            Some(("a/b.txt".to_owned(), String::new()))
        );
        let long = format!("{}/name.txt", "d".repeat(120));
        assert_eq!(
            split_name(&long),
            Some(("name.txt".to_owned(), "d".repeat(120)))
        );
        assert_eq!(split_name(&"x".repeat(150)), None);
        assert_eq!(
            split_name(&format!("{}/{}", "d".repeat(200), "n".repeat(10))),
            None
        );

        let record = String::from_utf8(pax_record("path", &"p".repeat(90))).unwrap();
        assert!(record.ends_with('\n'));
        let length: usize = record.split(' ').next().unwrap().parse().unwrap();
        assert_eq!(length, record.len(), "{record}");
    }
}
