use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_geometry::{BakedGeometry, EditableMesh, RenderVertex};
use glam::{Vec2, Vec3};

use crate::blobs::BlobHash;

const MAGIC: [u8; 8] = *b"ASTCOOK\n";
pub const COOK_VERSION: u32 = 2;

static BAKES: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);

pub fn counters() -> (u64, u64) {
    (BAKES.load(Ordering::Relaxed), HITS.load(Ordering::Relaxed))
}

pub(super) fn note_bake() {
    BAKES.fetch_add(1, Ordering::Relaxed);
}

fn dir_of(cooked: &Path) -> PathBuf {
    cooked
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

fn path(dir: &Path, hash: BlobHash) -> PathBuf {
    dir.join("meshes").join(format!("{}.cooked", hash.to_hex()))
}

fn align(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(8) {
        out.push(0);
    }
}

fn push_u32s(out: &mut Vec<u8>, values: impl IntoIterator<Item = u32>) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    align(out);
}

const CORNER_WORDS: usize = 13;
const VERTEX_WORDS: usize = 14;

fn push_f32s(out: &mut Vec<u8>, values: impl IntoIterator<Item = f32>) {
    push_u32s(out, values.into_iter().map(f32::to_bits));
}

pub(super) fn encode(mesh: &EditableMesh, baked: &BakedGeometry) -> Vec<u8> {
    let corners: usize = mesh.faces.iter().map(|face| face.corners.len()).sum();
    let mut out = Vec::with_capacity(
        128 + mesh.positions.len() * 12
            + corners * CORNER_WORDS * 4
            + baked.vertices.len() * VERTEX_WORDS * 4
            + baked.indices.len() * 4,
    );
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&COOK_VERSION.to_le_bytes());
    out.extend_from_slice(&mesh.smooth_angle.to_bits().to_le_bytes());
    for count in [
        mesh.positions.len(),
        mesh.faces.len(),
        corners,
        baked.vertices.len(),
        baked.indices.len(),
        baked.sections.len(),
        baked.hull.len(),
        baked.sources.len(),
    ] {
        out.extend_from_slice(&(count as u64).to_le_bytes());
    }
    out.extend_from_slice(&baked.key.to_le_bytes());
    push_f32s(
        &mut out,
        [baked.bounds.0, baked.bounds.1]
            .into_iter()
            .flat_map(|v| v.to_array()),
    );
    push_f32s(&mut out, mesh.positions.iter().flat_map(|p| p.to_array()));
    push_u32s(
        &mut out,
        mesh.faces.iter().flat_map(|face| {
            [
                face.corners.len() as u32,
                u32::from(face.material) | (u32::from(face.smooth) << 16),
            ]
        }),
    );
    push_u32s(
        &mut out,
        mesh.faces
            .iter()
            .flat_map(|face| face.corners.iter())
            .flat_map(|corner| {
                let normal = corner.normal.unwrap_or(Vec3::ZERO);
                let uv2 = corner.uv2.unwrap_or(Vec2::ZERO);
                let color = corner.color.unwrap_or([0.0; 4]);
                let has = u32::from(corner.normal.is_some())
                    | u32::from(corner.uv2.is_some()) << 1
                    | u32::from(corner.seam) << 2
                    | u32::from(corner.color.is_some()) << 3;
                [
                    corner.vertex,
                    corner.uv.x.to_bits(),
                    corner.uv.y.to_bits(),
                    has,
                    normal.x.to_bits(),
                    normal.y.to_bits(),
                    normal.z.to_bits(),
                    uv2.x.to_bits(),
                    uv2.y.to_bits(),
                    color[0].to_bits(),
                    color[1].to_bits(),
                    color[2].to_bits(),
                    color[3].to_bits(),
                ]
            }),
    );
    push_f32s(
        &mut out,
        baked.vertices.iter().flat_map(|v| {
            [
                v.position[0],
                v.position[1],
                v.position[2],
                v.normal[0],
                v.normal[1],
                v.normal[2],
                v.uv[0],
                v.uv[1],
                v.uv2[0],
                v.uv2[1],
                v.color[0],
                v.color[1],
                v.color[2],
                v.color[3],
            ]
        }),
    );
    push_u32s(&mut out, baked.indices.iter().copied());
    push_u32s(
        &mut out,
        baked
            .sections
            .iter()
            .flat_map(|section| [u32::from(section.material), section.start, section.count]),
    );
    push_f32s(&mut out, baked.hull.iter().flat_map(|p| p.to_array()));
    push_u32s(&mut out, baked.sources.iter().copied());
    out
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn u64(&mut self) -> Option<u64> {
        let value = u64::from_le_bytes(self.bytes.get(self.at..self.at + 8)?.try_into().ok()?);
        self.at += 8;
        Some(value)
    }

    fn words(&mut self, count: usize) -> Option<&'a [u32]> {
        let end = self.at.checked_add(count.checked_mul(4)?)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end.next_multiple_of(8);
        bytemuck::try_cast_slice(slice).ok()
    }
}

fn f(word: u32) -> f32 {
    f32::from_bits(word)
}

pub(super) fn decode(bytes: &[u8]) -> Option<(EditableMesh, BakedGeometry)> {
    if bytes.len() < 16 || bytes[..8] != MAGIC {
        return None;
    }
    if u32::from_le_bytes(bytes[8..12].try_into().ok()?) != COOK_VERSION {
        return None;
    }
    let smooth_angle = f32::from_bits(u32::from_le_bytes(bytes[12..16].try_into().ok()?));
    let mut cursor = Cursor { bytes, at: 16 };
    let mut counts = [0usize; 8];
    for count in &mut counts {
        *count = usize::try_from(cursor.u64()?).ok()?;
    }
    let [
        positions,
        faces,
        corners,
        vertices,
        indices,
        sections,
        hull,
        sources,
    ] = counts;
    let key = cursor.u64()?;
    let bounds = cursor.words(6)?;
    let positions = cursor.words(positions.checked_mul(3)?)?;
    let face_words = cursor.words(faces.checked_mul(2)?)?;
    let corner_words = cursor.words(corners.checked_mul(CORNER_WORDS)?)?;
    let vertex_words = cursor.words(vertices.checked_mul(VERTEX_WORDS)?)?;
    let index_words = cursor.words(indices)?;
    let section_words = cursor.words(sections.checked_mul(3)?)?;
    let hull_words = cursor.words(hull.checked_mul(3)?)?;
    let source_words = cursor.words(sources)?;

    let mut mesh = EditableMesh::with_capacity(positions.len() / 3, faces);
    mesh.smooth_angle = smooth_angle;
    mesh.positions = positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| Vec3::new(f(p[0]), f(p[1]), f(p[2])))
        .collect();
    let mut corner_at = 0usize;
    for face in face_words.as_chunks::<2>().0 {
        let count = face[0] as usize;
        let corners =
            corner_words.get(corner_at * CORNER_WORDS..(corner_at + count) * CORNER_WORDS)?;
        corner_at += count;
        mesh.faces.push(asterune_geometry::Face {
            corners: corners
                .as_chunks::<CORNER_WORDS>()
                .0
                .iter()
                .map(|c| asterune_geometry::Corner {
                    vertex: c[0],
                    uv: Vec2::new(f(c[1]), f(c[2])),
                    normal: (c[3] & 1 != 0).then(|| Vec3::new(f(c[4]), f(c[5]), f(c[6]))),
                    uv2: (c[3] & 2 != 0).then(|| Vec2::new(f(c[7]), f(c[8]))),
                    seam: c[3] & 4 != 0,
                    color: (c[3] & 8 != 0).then(|| [f(c[9]), f(c[10]), f(c[11]), f(c[12])]),
                })
                .collect(),
            material: (face[1] & 0xffff) as u16,
            smooth: face[1] >> 16 != 0,
        });
    }
    if corner_at != corners {
        return None;
    }
    let baked = BakedGeometry {
        key,
        vertices: vertex_words
            .as_chunks::<VERTEX_WORDS>()
            .0
            .iter()
            .map(|v| RenderVertex {
                position: [f(v[0]), f(v[1]), f(v[2])],
                normal: [f(v[3]), f(v[4]), f(v[5])],
                uv: [f(v[6]), f(v[7])],
                uv2: [f(v[8]), f(v[9])],
                color: [f(v[10]), f(v[11]), f(v[12]), f(v[13])],
            })
            .collect(),
        indices: index_words.to_vec(),
        sections: section_words
            .as_chunks::<3>()
            .0
            .iter()
            .map(|s| asterune_geometry::Section {
                material: s[0] as u16,
                start: s[1],
                count: s[2],
            })
            .collect(),
        bounds: (
            Vec3::new(f(bounds[0]), f(bounds[1]), f(bounds[2])),
            Vec3::new(f(bounds[3]), f(bounds[4]), f(bounds[5])),
        ),
        hull: hull_words
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| Vec3::new(f(p[0]), f(p[1]), f(p[2])))
            .collect(),
        sources: source_words.to_vec(),
    };
    Some((mesh, baked))
}

pub(super) fn load(dir: &Path, hash: BlobHash) -> Option<(EditableMesh, BakedGeometry)> {
    let file = asterune_platform::fs::File::open(path(dir, hash)).ok()?;
    // Safety: the map is read-only and dropped before this returns; a cache
    // file is only ever replaced whole (renamed over), never written in
    // place, so the mapped bytes do not change under the read.
    #[cfg(not(target_family = "wasm"))]
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    #[cfg(target_family = "wasm")]
    let map = asterune_platform::fs::read(path(dir, hash)).ok()?;
    let Some(cooked) = decode(&map) else {
        drop(map);
        drop(file);
        let _ = asterune_platform::fs::remove_file(path(dir, hash));
        return None;
    };
    HITS.fetch_add(1, Ordering::Relaxed);
    Some(cooked)
}

pub(super) fn store(
    dir: &Path,
    hash: BlobHash,
    mesh: &std::sync::Arc<EditableMesh>,
    baked: &std::sync::Arc<BakedGeometry>,
) {
    let target = path(dir, hash);
    if asterune_platform::fs::is_file(&target) {
        return;
    }
    let (mesh, baked) = (std::sync::Arc::clone(mesh), std::sync::Arc::clone(baked));
    crate::blobs::background(move || {
        if !asterune_platform::fs::is_file(&target)
            && crate::blobs::cache_owner_exists(&dir_of(&target))
            && let Some(parent) = target.parent()
            && asterune_platform::fs::create_dir_all(parent).is_ok()
        {
            let _ = asterune_fs::atomic::Options::default()
                .sync(false)
                .write(&target, &encode(&mesh, &baked));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooked_mesh_reads_back_as_baked() {
        let mesh = asterune_geometry::part_mesh(
            asterune_geometry::Shape::Cylinder,
            Vec3::new(2.0, 3.0, 2.0),
        );
        let mut mesh = mesh;
        mesh.faces[0].corners[0].uv2 = Some(Vec2::new(0.25, 0.75));
        mesh.faces[0].corners[1].seam = true;
        mesh.faces[1].corners[0].color = Some([0.5, 0.25, 1.0, 0.75]);
        let mut baked = BakedGeometry::from_mesh(&mesh);
        assert!(
            baked
                .vertices
                .iter()
                .any(|v| v.color == [0.5, 0.25, 1.0, 0.75]),
            "the colour reaches the drawn mesh"
        );
        baked.hull = super::super::convex_hull(&baked);
        let bytes = encode(&mesh, &baked);
        let (mesh_back, baked_back) = decode(&bytes).unwrap();
        assert_eq!(mesh_back, mesh);
        assert_eq!(baked_back, baked);
        assert!(decode(&bytes[..bytes.len() - 8]).is_none(), "short");
        let dir = asterune_testkit::scratch_path("cooked");
        let hash = BlobHash::of(b"cylinder");
        store(
            &dir,
            hash,
            &std::sync::Arc::new(mesh),
            &std::sync::Arc::new(baked.clone()),
        );
        crate::blobs::flush_background();
        let (_, loaded) = load(&dir, hash).unwrap();
        assert_eq!(loaded, baked);
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }
}
