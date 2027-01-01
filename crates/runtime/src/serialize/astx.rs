use sha2::{Digest, Sha256};

use super::{
    BinaryError, load_binary_numbered, save_binary_excluding, save_binary_filtered,
    save_binary_subtree,
};
use crate::instance::{InstanceArena, InstanceId, SaveFilter};
use crate::place::Record;

const MAGIC: [u8; 8] = *b"ASTX\r\n\x1a\n";
const VERSION: u16 = 1;
const FLAG_ZSTD: u16 = 1;
const FLAG_LOCAL: u16 = 0;
const HEADER_LEN: usize = 8 + 2 + 2 + 4 + 4 + 32;
pub const MAX_UNCOMPRESSED_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = (HEADER_LEN + MAX_UNCOMPRESSED_BYTES) as u64;

#[derive(Debug)]
pub enum AstxError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u16),
    UnsupportedFlags(u16),
    TooLarge,
    LengthMismatch,
    Integrity,
    Compression(String),
    Payload(BinaryError),
}

impl std::fmt::Display for AstxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated ASTX header"),
            Self::BadMagic => f.write_str("invalid ASTX magic"),
            Self::UnsupportedVersion(version) => write!(f, "unsupported ASTX version {version}"),
            Self::UnsupportedFlags(flags) => write!(f, "unsupported ASTX flags 0x{flags:04x}"),
            Self::TooLarge => f.write_str("ASTX payload exceeds the 256 MiB limit"),
            Self::LengthMismatch => f.write_str("ASTX payload length does not match its header"),
            Self::Integrity => f.write_str("ASTX SHA-256 integrity check failed"),
            Self::Compression(error) => write!(f, "ASTX zstd error: {error}"),
            Self::Payload(error) => write!(f, "invalid ASTX instance payload: {error}"),
        }
    }
}

impl std::error::Error for AstxError {}

pub fn save_astx(arena: &InstanceArena) -> Result<Vec<u8>, AstxError> {
    save_astx_filtered(arena, SaveFilter::SaveAll)
}

pub fn save_astx_filtered(arena: &InstanceArena, filter: SaveFilter) -> Result<Vec<u8>, AstxError> {
    if definitely_oversized(arena, filter) {
        return Err(AstxError::TooLarge);
    }
    seal(save_binary_filtered(arena, filter))
}

fn definitely_oversized(arena: &InstanceArena, filter: SaveFilter) -> bool {
    let mut lower_bound = 0usize;
    for node in arena.iter() {
        if !arena.is_in_save_scope(node.id, filter) {
            continue;
        }
        for value in node.attributes.values() {
            if let crate::reflection::Variant::String(text) = value {
                lower_bound = lower_bound.saturating_add(text.len());
                if lower_bound > MAX_UNCOMPRESSED_BYTES {
                    return true;
                }
            }
        }
    }
    false
}

pub fn save_astx_excluding(
    arena: &InstanceArena,
    excluded: &[InstanceId],
) -> Result<Vec<u8>, AstxError> {
    seal(save_binary_excluding(arena, excluded))
}

pub fn save_astx_subtree(arena: &InstanceArena, root: InstanceId) -> Result<Vec<u8>, AstxError> {
    seal(save_binary_subtree(arena, root))
}

pub(crate) fn save_astx_records_open(
    records: Vec<Record>,
) -> Result<(Vec<u8>, Vec<InstanceId>), AstxError> {
    let (payload, outside) = super::binary::save_binary_records_open(records);
    Ok((seal(payload)?, outside))
}

pub fn save_astx_local(
    arena: &InstanceArena,
    excluded: &[InstanceId],
) -> Result<Vec<u8>, AstxError> {
    local(super::binary::save_binary_local(arena, excluded))
}

pub(crate) fn save_astx_records_open_local(
    records: Vec<Record>,
) -> Result<(Vec<u8>, Vec<InstanceId>), AstxError> {
    let (payload, outside) = super::binary::save_binary_records_open_local(records);
    Ok((local(payload)?, outside))
}

fn local(payload: Vec<u8>) -> Result<Vec<u8>, AstxError> {
    if payload.len() > MAX_UNCOMPRESSED_BYTES {
        return Err(AstxError::TooLarge);
    }
    let mut output = Vec::with_capacity(HEADER_LEN + payload.len());
    output.extend_from_slice(&MAGIC);
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(&FLAG_LOCAL.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&[0u8; 32]);
    output.extend_from_slice(&payload);
    Ok(output)
}

pub fn blob_refs(bytes: &[u8]) -> Vec<(crate::blobs::BlobKind, crate::blobs::BlobHash)> {
    if !is_local_astx(bytes) {
        return Vec::new();
    }
    super::binary::blob_refs_of(&bytes[HEADER_LEN..]).unwrap_or_default()
}

pub fn blobs_in(
    arena: &InstanceArena,
    wanted: &std::collections::HashSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)>,
) -> std::collections::HashMap<(crate::blobs::BlobKind, crate::blobs::BlobHash), std::sync::Arc<[u8]>>
{
    super::binary::blobs_in(arena, wanted)
}

pub fn missing_blobs(bytes: &[u8]) -> Vec<(crate::blobs::BlobKind, crate::blobs::BlobHash)> {
    if !is_local_astx(bytes) {
        return Vec::new();
    }
    let Ok(refs) = super::binary::blob_refs_of(&bytes[HEADER_LEN..]) else {
        return Vec::new();
    };
    let store = crate::blobs::project_store();
    refs.into_iter()
        .filter(|(kind, hash)| {
            store
                .as_ref()
                .is_none_or(|store| !store.contains(*kind, *hash))
        })
        .collect()
}

pub fn is_local_astx(bytes: &[u8]) -> bool {
    bytes.len() >= HEADER_LEN && bytes[..8] == MAGIC && bytes[10..12] == FLAG_LOCAL.to_le_bytes()
}

const FILE_LEVEL: i32 = 3;

fn seal(payload: Vec<u8>) -> Result<Vec<u8>, AstxError> {
    if payload.len() > MAX_UNCOMPRESSED_BYTES {
        return Err(AstxError::TooLarge);
    }
    let compressed = compress(&payload, FILE_LEVEL);
    let digest = Sha256::digest(&payload);
    let mut output = Vec::with_capacity(HEADER_LEN + compressed.len());
    output.extend_from_slice(&MAGIC);
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(&FLAG_ZSTD.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    output.extend_from_slice(&digest);
    output.extend_from_slice(&compressed);
    Ok(output)
}

fn compress(payload: &[u8], level: i32) -> Vec<u8> {
    const THREADED_FROM: usize = 2 * 1024 * 1024;
    let workers = asterune_platform::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    if payload.len() >= THREADED_FROM {
        let threaded = zstd::bulk::Compressor::new(level).and_then(|mut compressor| {
            compressor.set_parameter(zstd::zstd_safe::CParameter::NbWorkers(workers as u32))?;
            compressor.compress(payload)
        });
        if let Ok(compressed) = threaded {
            return compressed;
        }
    }
    thread_local! {
        static COMPRESSORS: std::cell::RefCell<Vec<(i32, zstd::bulk::Compressor<'static>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    COMPRESSORS
        .with(|compressors| {
            let mut compressors = compressors.try_borrow_mut().ok()?;
            let at = match compressors.iter().position(|(held, _)| *held == level) {
                Some(at) => at,
                None => {
                    compressors.push((level, zstd::bulk::Compressor::new(level).ok()?));
                    compressors.len() - 1
                }
            };
            compressors[at].1.compress(payload).ok()
        })
        .unwrap_or_else(|| {
            zstd::bulk::compress(payload, level).expect("zstd compression into Vec cannot fail")
        })
}

pub fn load_astx(bytes: &[u8]) -> Result<InstanceArena, AstxError> {
    load_astx_numbered(bytes, &[])
}

pub fn load_astx_numbered(bytes: &[u8], ids: &[InstanceId]) -> Result<InstanceArena, AstxError> {
    if bytes.len() < HEADER_LEN {
        return Err(AstxError::Truncated);
    }
    if bytes[..8] != MAGIC {
        return Err(AstxError::BadMagic);
    }
    let version = u16::from_le_bytes(bytes[8..10].try_into().unwrap());
    if version != VERSION {
        return Err(AstxError::UnsupportedVersion(version));
    }
    let flags = u16::from_le_bytes(bytes[10..12].try_into().unwrap());
    if flags == FLAG_LOCAL {
        let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if length > MAX_UNCOMPRESSED_BYTES || bytes.len() != HEADER_LEN + length {
            return Err(AstxError::LengthMismatch);
        }
        return load_binary_numbered(&bytes[HEADER_LEN..], ids).map_err(AstxError::Payload);
    }
    if flags != FLAG_ZSTD {
        return Err(AstxError::UnsupportedFlags(flags));
    }
    let uncompressed_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let stored_len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    if uncompressed_len > MAX_UNCOMPRESSED_BYTES || stored_len > MAX_UNCOMPRESSED_BYTES {
        return Err(AstxError::TooLarge);
    }
    if bytes.len() != HEADER_LEN + stored_len {
        return Err(AstxError::LengthMismatch);
    }
    let payload = zstd::bulk::decompress(&bytes[HEADER_LEN..], uncompressed_len)
        .map_err(|error| AstxError::Compression(error.to_string()))?;
    if payload.len() != uncompressed_len {
        return Err(AstxError::LengthMismatch);
    }
    let expected = &bytes[20..52];
    if Sha256::digest(&payload).as_slice() != expected {
        return Err(AstxError::Integrity);
    }
    load_binary_numbered(&payload, ids).map_err(AstxError::Payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{ClassId, InstanceComponent};

    #[test]
    fn astx_round_trips_and_rejects_tampering() {
        let mut arena = InstanceArena::new();
        arena.allocate(ClassId::Folder, "AnimationData", InstanceComponent::None);
        let bytes = save_astx(&arena).unwrap();
        assert_eq!(&bytes[..8], b"ASTX\r\n\x1a\n");
        assert_eq!(load_astx(&bytes).unwrap().iter().count(), 1);

        let mut corrupt = bytes;
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0x80;
        assert!(load_astx(&corrupt).is_err());
    }

    #[test]
    fn astx_round_trips_animation_content_ids() {
        let mut arena = InstanceArena::new();
        let id = arena.allocate(
            ClassId::Animation,
            "Walk",
            InstanceComponent::Animation(crate::instance::AnimationComponent {
                animation_id: "asset://walk".into(),
                clip: None,
            }),
        );
        let restored = load_astx(&save_astx(&arena).unwrap()).unwrap();
        assert!(matches!(
            &restored.get(id).unwrap().component,
            InstanceComponent::Animation(value) if value.animation_id == "asset://walk"
        ));
    }

    #[test]
    fn parallel_compression_round_trips_large_file() {
        let payload: Vec<u8> = (0..3_000_000u32)
            .map(|i| (i % 251) as u8 ^ (i >> 13) as u8)
            .collect();
        let threaded = compress(&payload, FILE_LEVEL);
        assert_eq!(
            zstd::bulk::decompress(&threaded, payload.len()).unwrap(),
            payload
        );
        assert_eq!(
            compress(&payload, FILE_LEVEL),
            threaded,
            "the same bytes every time"
        );
    }
}
