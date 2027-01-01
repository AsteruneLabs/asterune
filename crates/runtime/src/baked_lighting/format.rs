//! The `.astbake` file: a small header (what it is, what it was baked from)
//! and a zstd-compressed body.
//!
//! ```text
//! "ABAK"  version u32  kind u8  quality u8  bounces u8  0u8  inputs u64  body_len u64
//! zstd(body)
//! ```
//!
//! A probe grid's body: resolution 3×u32, size 3×f32, then per probe its
//! offset and validity (4×f32), then every probe's light map (interior texels,
//! RGBA halves), then every probe's distance map (interior texels, two halves).
//! A reflection cube's body: face size u32, mip count u32, then each mip's six
//! faces of RGB9E5 texels.
//!
//! Either body ends with its lighting scenarios: a count u32, then per
//! scenario its name (length u32, UTF-8) and what was baked with its lights
//! on, as the base's light maps (a grid) or mips (a cube) are written.
//!
//! A lightmap set's body: page size u32, page count u32, every page's
//! texels (RGBA halves, rows top down), then an Object count u32 and per
//! Object its unique id u64, source u64, page u32, vertex count u32, each
//! vertex (position 3×f32, normal 3×f32, uv 2×f32, uv2 2×f32, colour
//! 4×f32), index count u32 and its indices (u32).

use super::BakeQuality;
use super::octahedral::{IRRADIANCE_INTERIOR, VISIBILITY_INTERIOR};

const MAGIC: &[u8; 4] = b"ABAK";
const VERSION: u32 = 2;
const HEADER: usize = 4 + 4 + 4 + 8 + 8;
const MAX_BODY: u64 = 1 << 30;

pub const IRRADIANCE_TEXELS: usize = (IRRADIANCE_INTERIOR * IRRADIANCE_INTERIOR) as usize;
pub const VISIBILITY_TEXELS: usize = (VISIBILITY_INTERIOR * VISIBILITY_INTERIOR) as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakeKind {
    ProbeGrid,
    ReflectionCube,
    Lightmaps,
}

impl BakeKind {
    fn wire(self) -> u8 {
        match self {
            Self::ProbeGrid => 1,
            Self::ReflectionCube => 2,
            Self::Lightmaps => 3,
        }
    }
}

#[derive(Debug)]
pub enum BakeError {
    NotABake,
    Version(u32),
    Corrupt(String),
}

impl std::fmt::Display for BakeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotABake => write!(formatter, "not a baked lighting file"),
            Self::Version(version) => write!(
                formatter,
                "baked with a different engine (format {version}); bake it again"
            ),
            Self::Corrupt(why) => write!(formatter, "the bake is damaged: {why}"),
        }
    }
}

impl std::error::Error for BakeError {}

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeGridBake {
    pub inputs: u64,
    pub quality: BakeQuality,
    pub bounces: u8,
    pub resolution: [u32; 3],
    pub size: [f32; 3],
    pub probes: Vec<[f32; 4]>,
    pub irradiance: Vec<[u16; 4]>,
    pub visibility: Vec<[u16; 2]>,
    pub scenarios: Vec<ScenarioLayer<Vec<[u16; 4]>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioLayer<T> {
    pub scenario: String,
    pub data: T,
}

impl ProbeGridBake {
    pub fn probe_count(&self) -> usize {
        self.resolution.iter().map(|&axis| axis as usize).product()
    }

    pub fn empty(resolution: [u32; 3], size: [f32; 3]) -> Self {
        let count: usize = resolution.iter().map(|&axis| axis as usize).product();
        Self {
            inputs: 0,
            quality: BakeQuality::Production,
            bounces: 0,
            resolution,
            size,
            probes: vec![[0.0, 0.0, 0.0, 1.0]; count],
            irradiance: vec![[0; 4]; count * IRRADIANCE_TEXELS],
            visibility: vec![[0; 2]; count * VISIBILITY_TEXELS],
            scenarios: Vec::new(),
        }
    }

    pub fn bytes(&self) -> usize {
        self.probes.len() * 16
            + self.irradiance.len() * 8 * (1 + self.scenarios.len())
            + self.visibility.len() * 4
    }

    pub fn probe_index(&self, [x, y, z]: [u32; 3]) -> usize {
        let [rx, ry, _] = self.resolution;
        ((z * ry + y) * rx + x) as usize
    }

    fn validate(&self) -> Result<(), BakeError> {
        if self
            .resolution
            .iter()
            .any(|&axis| !(2..=super::MAX_AXIS_PROBES).contains(&axis))
        {
            return Err(BakeError::Corrupt(format!(
                "a grid of {:?} probes",
                self.resolution
            )));
        }
        let count = self.probe_count();
        if self.probes.len() != count
            || self.irradiance.len() != count * IRRADIANCE_TEXELS
            || self.visibility.len() != count * VISIBILITY_TEXELS
            || self
                .scenarios
                .iter()
                .any(|layer| layer.data.len() != self.irradiance.len())
        {
            return Err(BakeError::Corrupt("its maps do not match its grid".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionBake {
    pub inputs: u64,
    pub quality: BakeQuality,
    pub size: u32,
    pub mips: Vec<Vec<u32>>,
    pub scenarios: Vec<ScenarioLayer<Vec<Vec<u32>>>>,
}

impl ReflectionBake {
    pub fn bytes(&self) -> usize {
        self.mips.iter().map(|mip| mip.len() * 4).sum::<usize>() * (1 + self.scenarios.len())
    }

    fn validate(&self) -> Result<(), BakeError> {
        if self.size == 0 || self.size > 4096 || self.mips.is_empty() || self.mips.len() > 13 {
            return Err(BakeError::Corrupt("an impossible cube".into()));
        }
        for (level, mip) in self.mips.iter().enumerate() {
            let edge = (self.size >> level).max(1) as usize;
            if mip.len() != edge * edge * 6 {
                return Err(BakeError::Corrupt(format!("mip {level} is the wrong size")));
            }
        }
        let shaped = |mips: &Vec<Vec<u32>>| {
            mips.len() == self.mips.len()
                && mips
                    .iter()
                    .zip(&self.mips)
                    .all(|(mip, base)| mip.len() == base.len())
        };
        if !self.scenarios.iter().all(|layer| shaped(&layer.data)) {
            return Err(BakeError::Corrupt(
                "a scenario's cube does not match its own".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightmapBake {
    pub inputs: u64,
    pub quality: BakeQuality,
    pub bounces: u8,
    pub page_size: u32,
    pub pages: Vec<Vec<[u16; 4]>>,
    pub objects: Vec<LightmappedObject>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightmappedObject {
    pub unique_id: u64,
    pub source: u64,
    pub page: u32,
    pub vertices: Vec<LightmapVertex>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightmapVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [f32; 4],
}

pub const MAX_LIGHTMAP_PAGE: u32 = 8192;

impl LightmapBake {
    pub fn bytes(&self) -> usize {
        self.pages.iter().map(|page| page.len() * 8).sum::<usize>()
            + self
                .objects
                .iter()
                .map(|object| object.vertices.len() * 56 + object.indices.len() * 4)
                .sum::<usize>()
    }

    pub fn object(&self, unique_id: u64) -> Option<&LightmappedObject> {
        self.object_index(unique_id).map(|at| &self.objects[at])
    }

    pub fn object_index(&self, unique_id: u64) -> Option<usize> {
        self.objects
            .binary_search_by_key(&unique_id, |object| object.unique_id)
            .ok()
    }

    fn validate(&self) -> Result<(), BakeError> {
        if self.page_size == 0 || self.page_size > MAX_LIGHTMAP_PAGE || self.pages.len() > 256 {
            return Err(BakeError::Corrupt("impossible lightmap pages".into()));
        }
        let texels = (self.page_size * self.page_size) as usize;
        if self.pages.iter().any(|page| page.len() != texels) {
            return Err(BakeError::Corrupt("a page is the wrong size".into()));
        }
        for object in &self.objects {
            if object.page as usize >= self.pages.len()
                || object.indices.len() % 3 != 0
                || object
                    .indices
                    .iter()
                    .any(|&index| index as usize >= object.vertices.len())
            {
                return Err(BakeError::Corrupt("an Object's mesh is broken".into()));
            }
        }
        if !self.objects.is_sorted_by_key(|object| object.unique_id) {
            return Err(BakeError::Corrupt("its Objects are out of order".into()));
        }
        Ok(())
    }
}

pub fn encode_lightmaps(bake: &LightmapBake) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + bake.bytes());
    body.extend_from_slice(&bake.page_size.to_le_bytes());
    body.extend_from_slice(&(bake.pages.len() as u32).to_le_bytes());
    for page in &bake.pages {
        write_rgba(&mut body, page);
    }
    body.extend_from_slice(&(bake.objects.len() as u32).to_le_bytes());
    for object in &bake.objects {
        body.extend_from_slice(&object.unique_id.to_le_bytes());
        body.extend_from_slice(&object.source.to_le_bytes());
        body.extend_from_slice(&object.page.to_le_bytes());
        body.extend_from_slice(&(object.vertices.len() as u32).to_le_bytes());
        for vertex in &object.vertices {
            let values = vertex
                .position
                .iter()
                .chain(&vertex.normal)
                .chain(&vertex.uv)
                .chain(&vertex.uv2)
                .chain(&vertex.color);
            for value in values {
                body.extend_from_slice(&value.to_le_bytes());
            }
        }
        body.extend_from_slice(&(object.indices.len() as u32).to_le_bytes());
        for index in &object.indices {
            body.extend_from_slice(&index.to_le_bytes());
        }
    }
    header(
        BakeKind::Lightmaps,
        bake.quality,
        bake.bounces,
        bake.inputs,
        &body,
    )
}

fn write_name(body: &mut Vec<u8>, name: &str) {
    body.extend_from_slice(&(name.len() as u32).to_le_bytes());
    body.extend_from_slice(name.as_bytes());
}

fn write_rgba(body: &mut Vec<u8>, texels: &[[u16; 4]]) {
    for texel in texels {
        for value in texel {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
}

fn write_mips(body: &mut Vec<u8>, mips: &[Vec<u32>]) {
    for mip in mips {
        for texel in mip {
            body.extend_from_slice(&texel.to_le_bytes());
        }
    }
}

fn header(kind: BakeKind, quality: BakeQuality, bounces: u8, inputs: u64, body: &[u8]) -> Vec<u8> {
    let compressed = zstd::bulk::compress(body, 6).unwrap_or_else(|_| body.to_vec());
    let mut out = Vec::with_capacity(HEADER + compressed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&[kind.wire(), quality.to_wire(), bounces, 0]);
    out.extend_from_slice(&inputs.to_le_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&compressed);
    out
}

pub fn encode_grid(grid: &ProbeGridBake) -> Vec<u8> {
    let mut body = Vec::with_capacity(24 + grid.bytes());
    for axis in grid.resolution {
        body.extend_from_slice(&axis.to_le_bytes());
    }
    for extent in grid.size {
        body.extend_from_slice(&extent.to_le_bytes());
    }
    for probe in &grid.probes {
        for value in probe {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
    write_rgba(&mut body, &grid.irradiance);
    for texel in &grid.visibility {
        for value in texel {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
    body.extend_from_slice(&(grid.scenarios.len() as u32).to_le_bytes());
    for layer in &grid.scenarios {
        write_name(&mut body, &layer.scenario);
        write_rgba(&mut body, &layer.data);
    }
    header(
        BakeKind::ProbeGrid,
        grid.quality,
        grid.bounces,
        grid.inputs,
        &body,
    )
}

pub fn encode_reflection(cube: &ReflectionBake) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + cube.bytes());
    body.extend_from_slice(&cube.size.to_le_bytes());
    body.extend_from_slice(&(cube.mips.len() as u32).to_le_bytes());
    write_mips(&mut body, &cube.mips);
    body.extend_from_slice(&(cube.scenarios.len() as u32).to_le_bytes());
    for layer in &cube.scenarios {
        write_name(&mut body, &layer.scenario);
        write_mips(&mut body, &layer.data);
    }
    header(
        BakeKind::ReflectionCube,
        cube.quality,
        0,
        cube.inputs,
        &body,
    )
}

pub fn peek(bytes: &[u8]) -> Result<(BakeKind, u64), BakeError> {
    let (kind, _, _, inputs, _) = read_header(bytes)?;
    Ok((kind, inputs))
}

fn read_header(bytes: &[u8]) -> Result<(BakeKind, BakeQuality, u8, u64, u64), BakeError> {
    if bytes.len() < HEADER || &bytes[..4] != MAGIC {
        return Err(BakeError::NotABake);
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes"));
    if version != VERSION {
        return Err(BakeError::Version(version));
    }
    let kind = match bytes[8] {
        1 => BakeKind::ProbeGrid,
        2 => BakeKind::ReflectionCube,
        3 => BakeKind::Lightmaps,
        other => return Err(BakeError::Corrupt(format!("unknown kind {other}"))),
    };
    let quality = BakeQuality::from_wire(bytes[9]);
    let bounces = bytes[10];
    let inputs = u64::from_le_bytes(bytes[12..20].try_into().expect("eight bytes"));
    let body = u64::from_le_bytes(bytes[20..28].try_into().expect("eight bytes"));
    if body > MAX_BODY {
        return Err(BakeError::Corrupt("it claims to be too large".into()));
    }
    Ok((kind, quality, bounces, inputs, body))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], BakeError> {
        let slice = self
            .bytes
            .get(self.at..self.at + N)
            .ok_or_else(|| BakeError::Corrupt("it ends early".into()))?;
        self.at += N;
        Ok(slice.try_into().expect("N bytes"))
    }

    fn u32(&mut self) -> Result<u32, BakeError> {
        self.take::<4>().map(u32::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32, BakeError> {
        self.take::<4>().map(f32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, BakeError> {
        self.take::<8>().map(u64::from_le_bytes)
    }

    fn count(&mut self, each: usize) -> Result<usize, BakeError> {
        let count = self.u32()? as usize;
        if count.saturating_mul(each) > self.bytes.len().saturating_sub(self.at) {
            return Err(BakeError::Corrupt("it claims more than it holds".into()));
        }
        Ok(count)
    }

    fn u16(&mut self) -> Result<u16, BakeError> {
        self.take::<2>().map(u16::from_le_bytes)
    }

    fn name(&mut self) -> Result<String, BakeError> {
        let length = self.u32()? as usize;
        let bytes = self
            .bytes
            .get(self.at..self.at + length)
            .ok_or_else(|| BakeError::Corrupt("it ends early".into()))?;
        self.at += length;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| BakeError::Corrupt("a scenario's name is not text".into()))
    }

    fn rgba(&mut self, count: usize) -> Result<Vec<[u16; 4]>, BakeError> {
        let mut texels = Vec::with_capacity(count);
        for _ in 0..count {
            texels.push([self.u16()?, self.u16()?, self.u16()?, self.u16()?]);
        }
        Ok(texels)
    }

    fn mips(&mut self, size: u32, levels: u32) -> Result<Vec<Vec<u32>>, BakeError> {
        let mut mips = Vec::with_capacity(levels as usize);
        for level in 0..levels {
            let edge = (size >> level).max(1) as usize;
            let mut mip = Vec::with_capacity(edge * edge * 6);
            for _ in 0..edge * edge * 6 {
                mip.push(self.u32()?);
            }
            mips.push(mip);
        }
        Ok(mips)
    }

    fn scenario_count(&mut self, layer_bytes: usize) -> Result<usize, BakeError> {
        let count = self.u32()? as usize;
        let left = self.bytes.len().saturating_sub(self.at);
        if count.saturating_mul(layer_bytes.max(1)) > left {
            return Err(BakeError::Corrupt(
                "it claims more scenarios than it holds".into(),
            ));
        }
        Ok(count)
    }
}

pub fn decode(bytes: &[u8]) -> Result<super::ProbeGridOrCube, BakeError> {
    let (kind, quality, bounces, inputs, body_len) = read_header(bytes)?;
    let body = zstd::bulk::decompress(&bytes[HEADER..], body_len as usize)
        .map_err(|error| BakeError::Corrupt(error.to_string()))?;
    if body.len() as u64 != body_len {
        return Err(BakeError::Corrupt("its body is the wrong size".into()));
    }
    let mut reader = Reader {
        bytes: &body,
        at: 0,
    };
    match kind {
        BakeKind::ProbeGrid => {
            let resolution = [reader.u32()?, reader.u32()?, reader.u32()?];
            let size = [reader.f32()?, reader.f32()?, reader.f32()?];
            if resolution
                .iter()
                .any(|&axis| !(2..=super::MAX_AXIS_PROBES).contains(&axis))
            {
                return Err(BakeError::Corrupt(format!(
                    "a grid of {resolution:?} probes"
                )));
            }
            let count: usize = resolution.iter().map(|&axis| axis as usize).product();
            let mut probes = Vec::with_capacity(count);
            for _ in 0..count {
                probes.push([reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?]);
            }
            let irradiance = reader.rgba(count * IRRADIANCE_TEXELS)?;
            let mut visibility = Vec::with_capacity(count * VISIBILITY_TEXELS);
            for _ in 0..count * VISIBILITY_TEXELS {
                visibility.push([reader.u16()?, reader.u16()?]);
            }
            let layers = reader.scenario_count(irradiance.len() * 8)?;
            let mut scenarios = Vec::with_capacity(layers);
            for _ in 0..layers {
                let scenario = reader.name()?;
                let data = reader.rgba(irradiance.len())?;
                scenarios.push(ScenarioLayer { scenario, data });
            }
            let grid = ProbeGridBake {
                inputs,
                quality,
                bounces,
                resolution,
                size,
                probes,
                irradiance,
                visibility,
                scenarios,
            };
            grid.validate()?;
            Ok(super::ProbeGridOrCube::Grid(grid))
        }
        BakeKind::ReflectionCube => {
            let size = reader.u32()?;
            let levels = reader.u32()?;
            if size == 0 || size > 4096 || levels == 0 || levels > 13 {
                return Err(BakeError::Corrupt("an impossible cube".into()));
            }
            let mips = reader.mips(size, levels)?;
            let cube_bytes = mips.iter().map(Vec::len).sum::<usize>() * 4;
            let layers = reader.scenario_count(cube_bytes)?;
            let mut scenarios = Vec::with_capacity(layers);
            for _ in 0..layers {
                let scenario = reader.name()?;
                let data = reader.mips(size, levels)?;
                scenarios.push(ScenarioLayer { scenario, data });
            }
            let cube = ReflectionBake {
                inputs,
                quality,
                size,
                mips,
                scenarios,
            };
            cube.validate()?;
            Ok(super::ProbeGridOrCube::Cube(cube))
        }
        BakeKind::Lightmaps => {
            let page_size = reader.u32()?;
            if page_size == 0 || page_size > MAX_LIGHTMAP_PAGE {
                return Err(BakeError::Corrupt("impossible lightmap pages".into()));
            }
            let texels = (page_size * page_size) as usize;
            let page_count = reader.count(texels * 8)?;
            let mut pages = Vec::with_capacity(page_count);
            for _ in 0..page_count {
                pages.push(reader.rgba(texels)?);
            }
            let object_count = reader.count(24)?;
            let mut objects = Vec::with_capacity(object_count);
            for _ in 0..object_count {
                let unique_id = reader.u64()?;
                let source = reader.u64()?;
                let page = reader.u32()?;
                let vertex_count = reader.count(56)?;
                let mut vertices = Vec::with_capacity(vertex_count);
                for _ in 0..vertex_count {
                    let mut values = [0.0f32; 14];
                    for value in &mut values {
                        *value = reader.f32()?;
                    }
                    vertices.push(LightmapVertex {
                        position: [values[0], values[1], values[2]],
                        normal: [values[3], values[4], values[5]],
                        uv: [values[6], values[7]],
                        uv2: [values[8], values[9]],
                        color: [values[10], values[11], values[12], values[13]],
                    });
                }
                let index_count = reader.count(4)?;
                let mut indices = Vec::with_capacity(index_count);
                for _ in 0..index_count {
                    indices.push(reader.u32()?);
                }
                objects.push(LightmappedObject {
                    unique_id,
                    source,
                    page,
                    vertices,
                    indices,
                });
            }
            let bake = LightmapBake {
                inputs,
                quality,
                bounces,
                page_size,
                pages,
                objects,
            };
            bake.validate()?;
            Ok(super::ProbeGridOrCube::Lightmaps(bake))
        }
    }
}
