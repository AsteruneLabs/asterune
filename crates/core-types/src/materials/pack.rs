use super::{MapKind, MaterialManifest};

pub const MAGIC: &[u8; 8] = b"ASTMAT\0\0";
pub const VERSION: u32 = 2;
const HEADER_BYTES: usize = 16;
const PAYLOAD_ALIGNMENT: usize = 16;

#[derive(Debug)]
pub enum PackError {
    BadMagic,
    UnsupportedVersion(u32),
    Truncated {
        need: usize,
        have: usize,
    },
    Manifest(String),
    Invalid(String),
    ChunkOutOfRange {
        material: String,
        map: MapKind,
        offset: u64,
        length: u64,
        payload: usize,
    },
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadMagic => write!(f, "not an astmat material pack"),
            Self::UnsupportedVersion(version) => {
                write!(f, "material pack version {version} is newer than {VERSION}")
            }
            Self::Truncated { need, have } => {
                write!(
                    f,
                    "material pack truncated: needed {need} bytes, have {have}"
                )
            }
            Self::Manifest(message) => write!(f, "material pack manifest: {message}"),
            Self::Invalid(message) => write!(f, "material pack invalid: {message}"),
            Self::ChunkOutOfRange {
                material,
                map,
                offset,
                length,
                payload,
            } => write!(
                f,
                "material pack chunk {material}/{} at {offset}+{length} runs past the {payload}-byte payload",
                map.slug()
            ),
        }
    }
}

impl std::error::Error for PackError {}

#[derive(Clone, Debug)]
pub struct MaterialPack {
    pub manifest: MaterialManifest,
    payload: Vec<u8>,
}

impl MaterialPack {
    pub fn parse(bytes: &[u8]) -> Result<Self, PackError> {
        let manifest = Self::read_manifest(bytes)?;
        let manifest_len = u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")) as usize;
        let manifest_end = HEADER_BYTES + manifest_len;

        let payload_start = manifest_end.next_multiple_of(PAYLOAD_ALIGNMENT);
        if bytes.len() < payload_start {
            return Err(PackError::Truncated {
                need: payload_start,
                have: bytes.len(),
            });
        }
        let payload = bytes[payload_start..].to_vec();

        for material in &manifest.materials {
            for map in &material.maps {
                let Some(chunk) = material.chunk(*map) else {
                    return Err(PackError::Invalid(format!(
                        "{} declares a {} map with no chunk",
                        material.material,
                        map.slug()
                    )));
                };
                let (size, levels) = chunk.extent(&manifest);
                let expected = chunk.format.mip_chain_bytes(size, levels);
                if chunk.length as usize != expected {
                    return Err(PackError::Invalid(format!(
                        "{}/{} is {} bytes, expected a {}-byte mip chain",
                        material.material,
                        map.slug(),
                        chunk.length,
                        expected
                    )));
                }
                let end = chunk.offset.saturating_add(chunk.length);
                if end as usize > payload.len() {
                    return Err(PackError::ChunkOutOfRange {
                        material: material.material.clone(),
                        map: *map,
                        offset: chunk.offset,
                        length: chunk.length,
                        payload: payload.len(),
                    });
                }
            }
        }

        Ok(Self { manifest, payload })
    }

    pub fn read_manifest(bytes: &[u8]) -> Result<MaterialManifest, PackError> {
        if bytes.len() < HEADER_BYTES {
            return Err(PackError::Truncated {
                need: HEADER_BYTES,
                have: bytes.len(),
            });
        }
        if &bytes[..8] != MAGIC {
            return Err(PackError::BadMagic);
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
        if version == 0 || version > VERSION {
            return Err(PackError::UnsupportedVersion(version));
        }
        let manifest_len = u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")) as usize;
        let manifest_end = HEADER_BYTES + manifest_len;
        if bytes.len() < manifest_end {
            return Err(PackError::Truncated {
                need: manifest_end,
                have: bytes.len(),
            });
        }
        let manifest: MaterialManifest = serde_json::from_slice(&bytes[HEADER_BYTES..manifest_end])
            .map_err(|error| PackError::Manifest(error.to_string()))?;
        manifest.validate().map_err(PackError::Invalid)?;
        Ok(manifest)
    }

    pub fn map_bytes(&self, entry: usize, map: MapKind) -> Option<&[u8]> {
        let material = self.manifest.materials.get(entry)?;
        let chunk = material.chunk(map)?;
        let start = chunk.offset as usize;
        self.payload.get(start..start + chunk.length as usize)
    }

    pub fn color_mean(&self, material: &str) -> Option<[f32; 3]> {
        let entry = self
            .manifest
            .materials
            .iter()
            .position(|definition| definition.material == material)?;
        let chunk = self.manifest.materials[entry].chunk(MapKind::Color)?;
        let bytes = self.map_bytes(entry, MapKind::Color)?;
        let (size, levels) = chunk.extent(&self.manifest);
        let level = (0..levels)
            .find(|level| (size >> level).max(1) <= 16)
            .unwrap_or(levels.checked_sub(1)?);
        let start = chunk.format.mip_chain_bytes(size, level);
        let edge = (size >> level).max(1);
        let bytes = bytes.get(start..)?;
        let texels = if edge <= 16 {
            super::encode::decode_level(bytes, edge, chunk.format)
        } else {
            // A single-level 4K pack must not decode millions of texels just
            // to build a material table. Sample a grid of independent BC
            // blocks, with the same bounded decoding cost as a 16x16 mip.
            let blocks = edge.div_ceil(4) as usize;
            let block_bytes = chunk.format.block_bytes() as usize;
            let mut sampled = Vec::with_capacity(16 * block_bytes);
            for y in 0..4 {
                for x in 0..4 {
                    let bx = (2 * x + 1) * blocks / 8;
                    let by = (2 * y + 1) * blocks / 8;
                    let at = (by * blocks + bx) * block_bytes;
                    sampled.extend_from_slice(bytes.get(at..at + block_bytes)?);
                }
            }
            super::encode::decode_level(&sampled, 16, chunk.format)
        };
        let linear = |byte: u8| {
            let value = f32::from(byte) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let mut sum = [0.0f32; 3];
        for texel in &texels {
            for channel in 0..3 {
                sum[channel] += linear(texel[channel]);
            }
        }
        let count = texels.len().max(1) as f32;
        Some(sum.map(|value| value / count))
    }

    pub fn release_payload(&mut self) {
        self.payload = Vec::new();
    }

    pub fn payload_len(&self) -> usize {
        self.payload.len()
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    pub fn encode(manifest: &MaterialManifest, payload: &[u8]) -> Result<Vec<u8>, PackError> {
        manifest.validate().map_err(PackError::Invalid)?;
        let json =
            serde_json::to_vec(manifest).map_err(|error| PackError::Manifest(error.to_string()))?;
        let manifest_end = HEADER_BYTES + json.len();
        let payload_start = manifest_end.next_multiple_of(PAYLOAD_ALIGNMENT);
        let mut bytes = Vec::with_capacity(payload_start + payload.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&json);
        bytes.resize(payload_start, 0);
        bytes.extend_from_slice(payload);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::{BlockFormat, MapChunk, MaterialAttribution, MaterialDefinition};

    fn tiny_manifest(chain: usize) -> MaterialManifest {
        let mut brick = MaterialDefinition::new("Brick");
        brick.maps = vec![MapKind::Color, MapKind::Normal];
        brick.chunks = vec![
            MapChunk {
                map: MapKind::Color,
                offset: 0,
                length: chain as u64,
                format: BlockFormat::Bc3,
                size: None,
            },
            MapChunk {
                map: MapKind::Normal,
                offset: chain as u64,
                length: chain as u64,
                format: BlockFormat::Bc3,
                size: None,
            },
        ];
        MaterialManifest {
            id: "test-set".into(),
            name: "Test".into(),
            description: String::new(),
            attribution: MaterialAttribution {
                license: "CC0-1.0".into(),
                ..Default::default()
            },
            layer_size: 4,
            mip_levels: 1,
            format: BlockFormat::Bc3,
            materials: vec![brick],
        }
    }

    #[test]
    fn pack_round_trips() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let manifest = tiny_manifest(chain);
        let payload: Vec<u8> = (0..chain * 2).map(|i| i as u8).collect();
        let bytes = MaterialPack::encode(&manifest, &payload).expect("encode");
        let pack = MaterialPack::parse(&bytes).expect("parse");
        assert_eq!(pack.manifest, manifest);
        assert_eq!(
            pack.map_bytes(0, MapKind::Color).unwrap(),
            &payload[..chain]
        );
        assert_eq!(
            pack.map_bytes(0, MapKind::Normal).unwrap(),
            &payload[chain..]
        );
        assert!(pack.map_bytes(0, MapKind::Surface).is_none());
    }

    #[test]
    fn color_mean_uses_linear_color_and_incomplete_mip_chains() {
        for (size, levels) in [(4, 1), (32, 1), (64, 2), (64, 7), (128, 1)] {
            let image = crate::materials::encode::Rgba::new(
                size,
                size,
                vec![128; (size * size * 4) as usize],
            )
            .unwrap();
            let bytes = crate::materials::encode::encode_mip_chain(
                &image,
                BlockFormat::Bc3,
                levels,
                crate::materials::mips::MipContent::Color,
            );
            let mut manifest = tiny_manifest(bytes.len());
            manifest.layer_size = size;
            manifest.mip_levels = levels;
            let payload = [bytes.as_slice(), bytes.as_slice()].concat();
            let pack =
                MaterialPack::parse(&MaterialPack::encode(&manifest, &payload).unwrap()).unwrap();
            let mean = pack.color_mean("Brick").expect("a colour map has a mean");
            for channel in mean {
                assert!((channel - 0.216).abs() < 0.025, "{size}/{levels}: {mean:?}");
            }
            assert!(pack.color_mean("Missing").is_none());
        }
    }

    #[test]
    fn out_of_range_chunk_rejected_at_parse() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let manifest = tiny_manifest(chain);
        let bytes = MaterialPack::encode(&manifest, &vec![0; chain]).expect("encode");
        assert!(matches!(
            MaterialPack::parse(&bytes),
            Err(PackError::ChunkOutOfRange { .. })
        ));
    }

    #[test]
    fn declared_map_without_chunk_rejected() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let mut manifest = tiny_manifest(chain);
        manifest.materials[0].chunks.pop();
        let bytes = MaterialPack::encode(&manifest, &vec![0; chain * 2]).expect("encode");
        assert!(matches!(
            MaterialPack::parse(&bytes),
            Err(PackError::Invalid(_))
        ));
    }

    #[test]
    fn wrong_length_chunk_rejected() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let mut manifest = tiny_manifest(chain);
        manifest.materials[0].chunks[0].length = chain as u64 - 16;
        let bytes = MaterialPack::encode(&manifest, &vec![0; chain * 2]).expect("encode");
        assert!(matches!(
            MaterialPack::parse(&bytes),
            Err(PackError::Invalid(_))
        ));
    }

    #[test]
    fn non_pack_file_rejected() {
        assert!(matches!(
            MaterialPack::parse(b"\x89PNG\r\n\x1a\n\0\0\0\0\0\0\0\0"),
            Err(PackError::BadMagic)
        ));
        assert!(matches!(
            MaterialPack::parse(b"short"),
            Err(PackError::Truncated { .. })
        ));
    }

    #[test]
    fn newer_pack_version_rejected() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let mut bytes =
            MaterialPack::encode(&tiny_manifest(chain), &vec![0; chain * 2]).expect("encode");
        bytes[8..12].copy_from_slice(&(VERSION + 1).to_le_bytes());
        assert!(matches!(
            MaterialPack::parse(&bytes),
            Err(PackError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn v1_pack_loads() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(4, 1);
        let mut bytes =
            MaterialPack::encode(&tiny_manifest(chain), &vec![0; chain * 2]).expect("encode");
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        let pack =
            MaterialPack::parse(&bytes).expect("a v1 pack is a v2 pack without the new parts");
        assert!(pack.manifest.materials[0].channels.is_off());
    }

    #[test]
    fn height_chunk_size_validation() {
        let chain = BlockFormat::Bc3.mip_chain_bytes(8, 1);
        let mut manifest = tiny_manifest(chain);
        manifest.layer_size = 8;
        let height = BlockFormat::Bc4.mip_chain_bytes(4, 3);
        manifest.materials[0].maps.push(MapKind::Height);
        manifest.materials[0].chunks.push(MapChunk {
            map: MapKind::Height,
            offset: (chain * 2) as u64,
            length: height as u64,
            format: BlockFormat::Bc4,
            size: Some(4),
        });
        manifest.materials[0].channels.clearcoat = 1.0;
        let bytes = MaterialPack::encode(&manifest, &vec![0; chain * 2 + height]).expect("encode");
        let pack = MaterialPack::parse(&bytes).expect("parse");
        assert_eq!(pack.map_bytes(0, MapKind::Height).unwrap().len(), height);
        assert_eq!(pack.manifest.materials[0].channels.clearcoat, 1.0);
    }
}
