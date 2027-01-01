use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Key, Result};

pub const EXTENSION: &str = "astv";
pub const FORMAT_VERSION: u16 = 1;
pub const BLOCK_SIZE: u32 = 256 * 1024;

pub(crate) const HEADER_MAGIC: &[u8; 8] = b"ASTV\r\n\x1a\n";
pub(crate) const FOOTER_MAGIC: &[u8; 8] = b"ASTVEND\x01";
pub(crate) const HEADER_LEN: u64 = 32;
pub(crate) const FOOTER_LEN: u64 = 96;
pub(crate) const TAG_LEN: u32 = 16;
pub(crate) const MAX_TOC_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) const FLAG_SEALED: u16 = 1;

pub(crate) const CODEC_STORED: u8 = 0;
pub(crate) const CODEC_ZSTD: u8 = 1;

pub(crate) fn header(volume_index: u16, archive_id: &[u8; 16]) -> [u8; HEADER_LEN as usize] {
    let mut bytes = [0u8; HEADER_LEN as usize];
    bytes[0..8].copy_from_slice(HEADER_MAGIC);
    bytes[8..10].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    bytes[10..12].copy_from_slice(&volume_index.to_le_bytes());
    bytes[16..32].copy_from_slice(archive_id);
    bytes
}

pub(crate) fn read_header(bytes: &[u8]) -> Result<(u16, [u8; 16])> {
    if bytes.len() < HEADER_LEN as usize || &bytes[0..8] != HEADER_MAGIC {
        return Err(Error::NotAVolume("no volume header".to_owned()));
    }
    let format = u16::from_le_bytes([bytes[8], bytes[9]]);
    if format != FORMAT_VERSION {
        return Err(Error::NotAVolume(format!(
            "format {format}; this engine reads format {FORMAT_VERSION}"
        )));
    }
    let index = u16::from_le_bytes([bytes[10], bytes[11]]);
    let mut id = [0u8; 16];
    id.copy_from_slice(&bytes[16..32]);
    Ok((index, id))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Footer {
    pub flags: u16,
    pub volume_count: u16,
    pub archive_len: u64,
    pub toc_offset: u64,
    pub toc_len: u64,
    pub archive_id: [u8; 16],
    pub toc_nonce: [u8; 24],
    pub key_check: [u8; 16],
}

impl Footer {
    pub fn sealed(&self) -> bool {
        self.flags & FLAG_SEALED != 0
    }

    pub fn to_bytes(&self) -> [u8; FOOTER_LEN as usize] {
        let mut bytes = [0u8; FOOTER_LEN as usize];
        bytes[0..8].copy_from_slice(FOOTER_MAGIC);
        bytes[8..10].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.flags.to_le_bytes());
        bytes[12..14].copy_from_slice(&self.volume_count.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.archive_len.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.toc_offset.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.toc_len.to_le_bytes());
        bytes[40..56].copy_from_slice(&self.archive_id);
        bytes[56..80].copy_from_slice(&self.toc_nonce);
        bytes[80..96].copy_from_slice(&self.key_check);
        bytes
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != FOOTER_LEN as usize || &bytes[0..8] != FOOTER_MAGIC {
            return Err(Error::NotAVolume("no volume footer".to_owned()));
        }
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u64_at =
            |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
        let format = u16_at(8);
        if format != FORMAT_VERSION {
            return Err(Error::NotAVolume(format!(
                "format {format}; this engine reads format {FORMAT_VERSION}"
            )));
        }
        let mut archive_id = [0u8; 16];
        archive_id.copy_from_slice(&bytes[40..56]);
        let mut toc_nonce = [0u8; 24];
        toc_nonce.copy_from_slice(&bytes[56..80]);
        let mut key_check = [0u8; 16];
        key_check.copy_from_slice(&bytes[80..96]);
        Ok(Self {
            flags: u16_at(10),
            volume_count: u16_at(12),
            archive_len: u64_at(16),
            toc_offset: u64_at(24),
            toc_len: u64_at(32),
            archive_id,
            toc_nonce,
            key_check,
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Toc {
    pub block_size: u32,
    pub entries: Vec<TocEntry>,
    pub blocks: Vec<TocBlock>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TocEntry {
    pub path: String,
    pub len: u64,
    pub sha256: [u8; 32],
    pub first_block: u32,
    pub block_count: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct TocBlock {
    pub volume: u16,
    pub offset: u64,
    pub stored: u32,
    pub raw: u32,
    pub codec: u8,
}

impl Toc {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let plain = bincode::serialize(self)
            .map_err(|error| Error::Corrupt(format!("table of contents: {error}")))?;
        zstd::bulk::compress(&plain, 19).map_err(Error::Io)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let plain = zstd::stream::decode_all(bytes)
            .map_err(|error| Error::Corrupt(format!("table of contents: {error}")))?;
        let toc: Self = bincode::deserialize(&plain)
            .map_err(|error| Error::Corrupt(format!("table of contents: {error}")))?;
        toc.validate()?;
        Ok(toc)
    }

    fn validate(&self) -> Result<()> {
        if self.block_size == 0 {
            return Err(Error::Corrupt("block size of zero".to_owned()));
        }
        for pair in self.entries.windows(2) {
            if pair[0].path >= pair[1].path {
                return Err(Error::Corrupt("table of contents out of order".to_owned()));
            }
        }
        for entry in &self.entries {
            let end = u64::from(entry.first_block) + u64::from(entry.block_count);
            if end > self.blocks.len() as u64 {
                return Err(Error::Corrupt(format!(
                    "{} has blocks past the end",
                    entry.path
                )));
            }
            let expected = entry.len.div_ceil(u64::from(self.block_size));
            if u64::from(entry.block_count) != expected {
                return Err(Error::Corrupt(format!(
                    "{} has the wrong block count",
                    entry.path
                )));
            }
            let raw: u64 = self.blocks
                [entry.first_block as usize..(entry.first_block + entry.block_count) as usize]
                .iter()
                .map(|block| u64::from(block.raw))
                .sum();
            if raw != entry.len {
                return Err(Error::Corrupt(format!(
                    "{} blocks do not add up",
                    entry.path
                )));
            }
        }
        for block in &self.blocks {
            if block.raw > self.block_size || block.codec > CODEC_ZSTD {
                return Err(Error::Corrupt("a block is malformed".to_owned()));
            }
        }
        Ok(())
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.entries
            .binary_search_by(|entry| entry.path.as_str().cmp(path))
            .ok()
    }
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.as_bytes().into())
}

fn block_nonce(content: &[u8; 32], index: u32) -> [u8; 24] {
    let digest = Sha256::new()
        .chain_update(b"asterune-volume-block-nonce")
        .chain_update(content)
        .chain_update(index.to_le_bytes())
        .finalize();
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&digest[..24]);
    nonce
}

fn block_aad(content: &[u8; 32], index: u32, raw: u32, codec: u8) -> [u8; 41] {
    let mut aad = [0u8; 41];
    aad[..32].copy_from_slice(content);
    aad[32..36].copy_from_slice(&index.to_le_bytes());
    aad[36..40].copy_from_slice(&raw.to_le_bytes());
    aad[40] = codec;
    aad
}

pub(crate) fn seal_block(
    key: &Key,
    content: &[u8; 32],
    index: u32,
    raw: u32,
    codec: u8,
    bytes: &[u8],
) -> Vec<u8> {
    let nonce = block_nonce(content, index);
    let aad = block_aad(content, index, raw, codec);
    cipher(key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: bytes,
                aad: &aad,
            },
        )
        .expect("sealing a block in memory does not fail")
}

pub(crate) fn open_block(
    key: &Key,
    content: &[u8; 32],
    index: u32,
    raw: u32,
    codec: u8,
    bytes: &[u8],
) -> Result<Vec<u8>> {
    let nonce = block_nonce(content, index);
    let aad = block_aad(content, index, raw, codec);
    cipher(key)
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: bytes,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Corrupt("a block failed its authentication".to_owned()))
}

pub(crate) fn seal_toc(
    key: &Key,
    nonce: &[u8; 24],
    archive_id: &[u8; 16],
    bytes: &[u8],
) -> Vec<u8> {
    cipher(key)
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: bytes,
                aad: archive_id,
            },
        )
        .expect("sealing the table in memory does not fail")
}

pub(crate) fn open_toc(
    key: &Key,
    nonce: &[u8; 24],
    archive_id: &[u8; 16],
    bytes: &[u8],
) -> Result<Vec<u8>> {
    cipher(key)
        .decrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: bytes,
                aad: archive_id,
            },
        )
        .map_err(|_| {
            Error::Key("the volume's table of contents does not open with this key".to_owned())
        })
}

pub(crate) fn key_check(key: &Key, archive_id: &[u8; 16]) -> [u8; 16] {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(b"asterune-volume-key-check");
    mac.update(archive_id);
    let digest = mac.finalize().into_bytes();
    let mut check = [0u8; 16];
    check.copy_from_slice(&digest[..16]);
    check
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::Io(std::io::Error::other(error.to_string())))?;
    Ok(bytes)
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
