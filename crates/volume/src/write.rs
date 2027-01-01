use asterune_platform::fs::{File, OpenOptions};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::format::{
    self, BLOCK_SIZE, CODEC_STORED, CODEC_ZSTD, FLAG_SEALED, Footer, HEADER_LEN, TAG_LEN, Toc,
    TocBlock, TocEntry,
};
use crate::{Error, Key, Result, normalize_path, volume_path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Packing {
    #[default]
    Compress,
    Store,
}

#[derive(Clone, Debug)]
pub struct WriteOptions {
    pub key: Option<Key>,
    pub level: i32,
    pub volume_limit: Option<u64>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            key: None,
            level: 9,
            volume_limit: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Target {
    File(PathBuf),
    Append(PathBuf),
}

impl Target {
    fn path(&self) -> &Path {
        match self {
            Self::File(path) | Self::Append(path) => path,
        }
    }
}

enum Source {
    Bytes(Vec<u8>),
    File(PathBuf),
}

pub struct Writer {
    options: WriteOptions,
    entries: BTreeMap<String, (Source, Packing)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenEntry {
    pub path: String,
    pub len: u64,
    pub stored: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub volumes: Vec<PathBuf>,
    pub entries: Vec<WrittenEntry>,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub sealed: bool,
    pub deduplicated: usize,
}

struct VolumeFile {
    path: PathBuf,
    file: BufWriter<File>,
    len: u64,
}

impl VolumeFile {
    fn create(path: PathBuf, index: u16, archive_id: &[u8; 16]) -> Result<Self> {
        let file = File::create(&path)?;
        let mut volume = Self {
            path,
            file: BufWriter::with_capacity(1 << 20, file),
            len: 0,
        };
        volume.write(&format::header(index, archive_id))?;
        Ok(volume)
    }

    fn append_to(path: PathBuf, archive_id: &[u8; 16]) -> Result<Self> {
        let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
        file.seek(SeekFrom::End(0))?;
        let mut volume = Self {
            path,
            file: BufWriter::with_capacity(1 << 20, file),
            len: 0,
        };
        volume.write(&format::header(0, archive_id))?;
        Ok(volume)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.file.write_all(bytes)?;
        self.len += bytes.len() as u64;
        Ok(())
    }
}

struct Made {
    stored: Vec<u8>,
    raw: u32,
    codec: u8,
}

impl Writer {
    pub fn new(options: WriteOptions) -> Self {
        Self {
            options,
            entries: BTreeMap::new(),
        }
    }

    pub fn add_bytes(&mut self, path: &str, bytes: Vec<u8>, packing: Packing) -> Result<()> {
        let path = normalize_path(path)?;
        self.entries.insert(path, (Source::Bytes(bytes), packing));
        Ok(())
    }

    pub fn add_file(&mut self, path: &str, file: PathBuf, packing: Packing) -> Result<()> {
        let path = normalize_path(path)?;
        self.entries.insert(path, (Source::File(file), packing));
        Ok(())
    }

    pub fn contains(&self, path: &str) -> bool {
        normalize_path(path).is_ok_and(|path| self.entries.contains_key(&path))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn write(self, target: &Target) -> Result<Written> {
        let archive_id: [u8; 16] = format::random()?;
        let first = match target {
            Target::File(path) => VolumeFile::create(path.clone(), 0, &archive_id)?,
            Target::Append(path) => VolumeFile::append_to(path.clone(), &archive_id)?,
        };
        let mut volumes = vec![first];
        let mut toc = Toc {
            block_size: BLOCK_SIZE,
            ..Toc::default()
        };
        let mut written_entries = Vec::with_capacity(self.entries.len());
        let mut seen: HashMap<[u8; 32], (u32, u32)> = HashMap::new();
        let mut raw_bytes = 0u64;
        let mut deduplicated = 0usize;
        let options = &self.options;

        for (path, (source, packing)) in self.entries {
            let (len, sha256) = match &source {
                Source::Bytes(bytes) => (bytes.len() as u64, format::sha256(bytes)),
                Source::File(file) => digest_file(file)?,
            };
            raw_bytes += len;
            if let Some(&(first_block, block_count)) = seen.get(&sha256) {
                deduplicated += 1;
                toc.entries.push(TocEntry {
                    path: path.clone(),
                    len,
                    sha256,
                    first_block,
                    block_count,
                });
                written_entries.push(WrittenEntry {
                    path,
                    len,
                    stored: 0,
                    sha256: hex(&sha256),
                });
                continue;
            }
            let first_block = u32::try_from(toc.blocks.len())
                .map_err(|_| Error::Corrupt("too many blocks for one volume".to_owned()))?;
            let mut stored = 0u64;
            let mut index = 0u32;
            let mut emit =
                |chunk: &[u8], volumes: &mut Vec<VolumeFile>, toc: &mut Toc| -> Result<()> {
                    let start = index;
                    let made: Vec<Made> = chunk
                        .par_chunks(BLOCK_SIZE as usize)
                        .enumerate()
                        .map(|(offset, block)| {
                            make_block(options, &sha256, start + offset as u32, block, packing)
                        })
                        .collect::<Result<_>>()?;
                    for block in made {
                        let size = block.stored.len() as u64;
                        let current = volumes.last().expect("there is always a volume");
                        if let Some(limit) = options.volume_limit
                            && current.len > HEADER_LEN
                            && current.len + size > limit
                        {
                            let next = u16::try_from(volumes.len())
                                .map_err(|_| Error::Corrupt("too many volume files".to_owned()))?;
                            let path = volume_path(target.path(), next);
                            volumes.push(VolumeFile::create(path, next, &archive_id)?);
                        }
                        let volume_index = (volumes.len() - 1) as u16;
                        let volume = volumes.last_mut().expect("just checked");
                        toc.blocks.push(TocBlock {
                            volume: volume_index,
                            offset: volume.len,
                            stored: block.stored.len() as u32,
                            raw: block.raw,
                            codec: block.codec,
                        });
                        volume.write(&block.stored)?;
                        stored += size;
                        index += 1;
                    }
                    Ok(())
                };
            match &source {
                Source::Bytes(bytes) => emit(bytes, &mut volumes, &mut toc)?,
                Source::File(file) => {
                    const BATCH: usize = 32 * BLOCK_SIZE as usize;
                    let mut reader = File::open(file)?;
                    let mut buffer = vec![0u8; BATCH];
                    let mut total = 0u64;
                    loop {
                        let filled = read_full(&mut reader, &mut buffer)?;
                        if filled == 0 {
                            break;
                        }
                        total += filled as u64;
                        emit(&buffer[..filled], &mut volumes, &mut toc)?;
                        if filled < BATCH {
                            break;
                        }
                    }
                    if total != len {
                        return Err(Error::Io(std::io::Error::other(format!(
                            "{} changed while it was being packed",
                            file.display()
                        ))));
                    }
                }
            }
            let block_count = index;
            seen.insert(sha256, (first_block, block_count));
            toc.entries.push(TocEntry {
                path: path.clone(),
                len,
                sha256,
                first_block,
                block_count,
            });
            written_entries.push(WrittenEntry {
                path,
                len,
                stored,
                sha256: hex(&sha256),
            });
        }

        let encoded = toc.encode()?;
        let toc_nonce: [u8; 24] = format::random()?;
        let (table, flags, key_check) = match &options.key {
            Some(key) => (
                format::seal_toc(key, &toc_nonce, &archive_id, &encoded),
                FLAG_SEALED,
                format::key_check(key, &archive_id),
            ),
            None => (encoded, 0, [0u8; 16]),
        };
        let volume_count = volumes.len() as u16;
        let first = &mut volumes[0];
        let toc_offset = first.len;
        first.write(&table)?;
        let footer = Footer {
            flags,
            volume_count,
            archive_len: first.len + format::FOOTER_LEN,
            toc_offset,
            toc_len: table.len() as u64,
            archive_id,
            toc_nonce: if options.key.is_some() {
                toc_nonce
            } else {
                [0; 24]
            },
            key_check,
        };
        first.write(&footer.to_bytes())?;

        let mut stored_bytes = 0;
        let mut paths = Vec::with_capacity(volumes.len());
        for volume in volumes {
            stored_bytes += volume.len;
            let file = volume
                .file
                .into_inner()
                .map_err(|error| Error::Io(error.into_error()))?;
            file.sync_all()?;
            paths.push(volume.path);
        }
        Ok(Written {
            volumes: paths,
            entries: written_entries,
            raw_bytes,
            stored_bytes,
            sealed: options.key.is_some(),
            deduplicated,
        })
    }
}

fn make_block(
    options: &WriteOptions,
    content: &[u8; 32],
    index: u32,
    block: &[u8],
    packing: Packing,
) -> Result<Made> {
    let raw = block.len() as u32;
    let compressed = match packing {
        Packing::Compress => {
            let packed = zstd::bulk::compress(block, options.level)?;
            (packed.len() < block.len() - block.len() / 50).then_some(packed)
        }
        Packing::Store => None,
    };
    let (codec, bytes) = match compressed {
        Some(packed) => (CODEC_ZSTD, packed),
        None => (CODEC_STORED, block.to_vec()),
    };
    let stored = match &options.key {
        Some(key) => format::seal_block(key, content, index, raw, codec, &bytes),
        None => bytes,
    };
    debug_assert!(options.key.is_none() || stored.len() as u32 >= TAG_LEN);
    Ok(Made { stored, raw, codec })
}

fn digest_file(path: &Path) -> Result<(u64, [u8; 32])> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut len = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        len += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((len, hasher.finalize().into()))
}

fn read_full(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(filled)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
