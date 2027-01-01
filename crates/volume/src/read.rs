use asterune_platform::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::format::{
    self, CODEC_STORED, CODEC_ZSTD, FOOTER_LEN, Footer, HEADER_LEN, MAX_TOC_BYTES, TAG_LEN, Toc,
    TocEntry,
};
use crate::write::hex;
use crate::{Error, Key, Result, volume_path};

#[derive(Clone)]
pub struct Volume {
    inner: Arc<Inner>,
}

struct Part {
    file: File,
    base: u64,
    limit: u64,
}

struct Inner {
    first: PathBuf,
    parts: Vec<Part>,
    toc: Toc,
    key: Option<Key>,
    archive_id: [u8; 16],
    archive_len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub len: u64,
    pub sha256: String,
}

impl std::fmt::Debug for Volume {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Volume")
            .field("first", &self.inner.first)
            .field("entries", &self.inner.toc.entries.len())
            .field("sealed", &self.inner.key.is_some())
            .finish()
    }
}

impl Volume {
    pub fn open(path: &Path, key: Option<&Key>) -> Result<Self> {
        Self::find(path, key)?.ok_or_else(|| {
            Error::NotAVolume(format!("{} does not end in a volume", path.display()))
        })
    }

    pub fn find(path: &Path, key: Option<&Key>) -> Result<Option<Self>> {
        let mut file = File::open(path)?;
        let file_len = file.seek(SeekFrom::End(0))?;
        if file_len < HEADER_LEN + FOOTER_LEN {
            return Ok(None);
        }
        let mut footer = [0u8; FOOTER_LEN as usize];
        read_exact_at(&file, &mut footer, file_len - FOOTER_LEN)?;
        if &footer[0..8] != format::FOOTER_MAGIC {
            return Ok(None);
        }
        let footer = Footer::parse(&footer)?;
        if footer.archive_len > file_len || footer.archive_len < HEADER_LEN + FOOTER_LEN {
            return Err(Error::Corrupt("the footer's length is wrong".to_owned()));
        }
        let base = file_len - footer.archive_len;
        let mut header = [0u8; HEADER_LEN as usize];
        read_exact_at(&file, &mut header, base)?;
        let (index, id) = format::read_header(&header)?;
        if index != 0 || id != footer.archive_id {
            return Err(Error::Corrupt(
                "the first volume's header does not match its footer".to_owned(),
            ));
        }
        let toc_end = footer
            .toc_offset
            .checked_add(footer.toc_len)
            .ok_or_else(|| Error::Corrupt("table of contents out of range".to_owned()))?;
        if footer.toc_offset < HEADER_LEN
            || toc_end + FOOTER_LEN != footer.archive_len
            || footer.toc_len > MAX_TOC_BYTES
        {
            return Err(Error::Corrupt("table of contents out of range".to_owned()));
        }
        let key = if footer.sealed() {
            let key = key.ok_or_else(|| {
                Error::Key("this volume is sealed and no key was given".to_owned())
            })?;
            if format::key_check(key, &footer.archive_id) != footer.key_check {
                return Err(Error::Key(
                    "this volume was sealed with another key".to_owned(),
                ));
            }
            Some(key.clone())
        } else {
            None
        };
        let mut table = vec![0u8; footer.toc_len as usize];
        read_exact_at(&file, &mut table, base + footer.toc_offset)?;
        let table = match &key {
            Some(key) => format::open_toc(key, &footer.toc_nonce, &footer.archive_id, &table)?,
            None => table,
        };
        let toc = Toc::decode(&table)?;

        let mut parts = vec![Part {
            file,
            base,
            limit: footer.toc_offset,
        }];
        for index in 1..footer.volume_count {
            let at = volume_path(path, index);
            let mut file = File::open(&at).map_err(|error| {
                Error::Io(std::io::Error::new(
                    error.kind(),
                    format!(
                        "{} (volume {index} of the game's content): {error}",
                        at.display()
                    ),
                ))
            })?;
            let len = file.seek(SeekFrom::End(0))?;
            let mut header = [0u8; HEADER_LEN as usize];
            read_exact_at(&file, &mut header, 0)?;
            let (found, id) = format::read_header(&header)?;
            if found != index || id != footer.archive_id {
                return Err(Error::Corrupt(format!(
                    "{} belongs to another build",
                    at.display()
                )));
            }
            parts.push(Part {
                file,
                base: 0,
                limit: len,
            });
        }
        for block in &toc.blocks {
            let part = parts
                .get(block.volume as usize)
                .ok_or_else(|| Error::Corrupt("a block is in a missing volume".to_owned()))?;
            let end = block.offset.checked_add(u64::from(block.stored));
            if block.offset < HEADER_LEN || end.is_none_or(|end| end > part.limit) {
                return Err(Error::Corrupt("a block is out of range".to_owned()));
            }
            if key.is_some() && block.stored < TAG_LEN {
                return Err(Error::Corrupt("a sealed block is too short".to_owned()));
            }
        }
        Ok(Some(Self {
            inner: Arc::new(Inner {
                first: path.to_path_buf(),
                parts,
                toc,
                key,
                archive_id: footer.archive_id,
                archive_len: footer.archive_len,
            }),
        }))
    }

    pub fn is_sealed(&self) -> bool {
        self.inner.key.is_some()
    }

    pub fn archive_id(&self) -> String {
        hex(&self.inner.archive_id)
    }

    pub fn archive_len(&self) -> u64 {
        self.inner.archive_len
    }

    pub fn volume_count(&self) -> usize {
        self.inner.parts.len()
    }

    pub fn len(&self) -> usize {
        self.inner.toc.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.toc.entries.is_empty()
    }

    fn describe(entry: &TocEntry) -> Entry {
        Entry {
            path: entry.path.clone(),
            len: entry.len,
            sha256: hex(&entry.sha256),
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        self.inner.toc.entries.iter().map(Self::describe)
    }

    pub fn entry(&self, path: &str) -> Option<Entry> {
        let path = crate::normalize_path(path).ok()?;
        self.inner
            .toc
            .find(&path)
            .map(|index| Self::describe(&self.inner.toc.entries[index]))
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entry(path).is_some()
    }

    pub fn list(&self, prefix: &str) -> Vec<Entry> {
        let prefix = prefix.replace('\\', "/");
        let prefix = prefix.trim_start_matches('/');
        let prefix = if prefix.is_empty() || prefix.ends_with('/') {
            prefix.to_owned()
        } else {
            format!("{prefix}/")
        };
        let entries = &self.inner.toc.entries;
        let start = entries.partition_point(|entry| entry.path.as_str() < prefix.as_str());
        entries[start..]
            .iter()
            .take_while(|entry| entry.path.starts_with(&prefix))
            .map(Self::describe)
            .collect()
    }

    pub fn is_dir(&self, path: &str) -> bool {
        !self.list(path).is_empty()
    }

    fn lookup(&self, path: &str) -> Result<usize> {
        let normalized = crate::normalize_path(path)?;
        self.inner
            .toc
            .find(&normalized)
            .ok_or(Error::NotFound(normalized))
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.read_limited(path, u64::MAX)
    }

    pub fn read_limited(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let index = self.lookup(path)?;
        let entry = &self.inner.toc.entries[index];
        if entry.len > limit {
            return Err(Error::TooLarge {
                path: entry.path.clone(),
                bytes: entry.len,
                limit,
            });
        }
        let mut bytes = Vec::with_capacity(entry.len as usize);
        for block in 0..entry.block_count {
            bytes.extend_from_slice(&self.inner.block(entry, block)?);
        }
        if self.inner.key.is_none() && format::sha256(&bytes) != entry.sha256 {
            return Err(Error::Corrupt(format!(
                "{} does not match its digest",
                entry.path
            )));
        }
        Ok(bytes)
    }

    pub fn reader(&self, path: &str) -> Result<EntryReader> {
        let index = self.lookup(path)?;
        Ok(EntryReader {
            inner: Arc::clone(&self.inner),
            entry: index,
            position: 0,
            cached: None,
        })
    }
}

impl Inner {
    fn block(&self, entry: &TocEntry, index: u32) -> Result<Vec<u8>> {
        let block = self.toc.blocks[(entry.first_block + index) as usize];
        let part = &self.parts[block.volume as usize];
        let mut stored = vec![0u8; block.stored as usize];
        read_exact_at(&part.file, &mut stored, part.base + block.offset)?;
        let packed = match &self.key {
            Some(key) => {
                format::open_block(key, &entry.sha256, index, block.raw, block.codec, &stored)?
            }
            None => stored,
        };
        let raw = match block.codec {
            CODEC_STORED => packed,
            CODEC_ZSTD => zstd::bulk::decompress(&packed, block.raw as usize)
                .map_err(|error| Error::Corrupt(format!("{}: {error}", entry.path)))?,
            _ => return Err(Error::Corrupt("unknown block codec".to_owned())),
        };
        if raw.len() != block.raw as usize {
            return Err(Error::Corrupt(format!(
                "{}: a block is the wrong size",
                entry.path
            )));
        }
        Ok(raw)
    }
}

pub struct EntryReader {
    inner: Arc<Inner>,
    entry: usize,
    position: u64,
    cached: Option<(u32, Vec<u8>)>,
}

impl EntryReader {
    pub fn len(&self) -> u64 {
        self.inner.toc.entries[self.entry].len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn path(&self) -> &str {
        &self.inner.toc.entries[self.entry].path
    }
}

impl Read for EntryReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let entry = &self.inner.toc.entries[self.entry];
        if buf.is_empty() || self.position >= entry.len {
            return Ok(0);
        }
        let block_size = u64::from(self.inner.toc.block_size);
        let index = (self.position / block_size) as u32;
        if self.cached.as_ref().is_none_or(|(at, _)| *at != index) {
            let bytes = self.inner.block(entry, index)?;
            self.cached = Some((index, bytes));
        }
        let (_, bytes) = self.cached.as_ref().expect("just filled");
        let offset = (self.position % block_size) as usize;
        let available = &bytes[offset.min(bytes.len())..];
        let count = available.len().min(buf.len());
        buf[..count].copy_from_slice(&available[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for EntryReader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let len = self.len() as i128;
        let target = match to {
            SeekFrom::Start(at) => at as i128,
            SeekFrom::End(delta) => len + delta as i128,
            SeekFrom::Current(delta) => self.position as i128 + delta as i128,
        };
        if target < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "seek before the start of the file",
            ));
        }
        self.position = target as u64;
        Ok(self.position)
    }
}

fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            let read = file.seek_read(&mut buf[done..], offset + done as u64)?;
            if read == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += read;
        }
        Ok(())
    }
    #[cfg(target_family = "wasm")]
    {
        file.read_exact_at(buf, offset)
    }
    #[cfg(not(any(unix, windows, target_family = "wasm")))]
    {
        compile_error!("volumes read at an offset with the platform's positional read");
    }
}
