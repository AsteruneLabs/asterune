use anyhow::{Result, bail, ensure};
use glam::Vec3;

use crate::scene::{ImportedMesh, ImportedScene, Primitive, SourceFormat, UpAxis};

const HEADER: usize = 80;
const COUNT: usize = 4;
const TRIANGLE: usize = 50;

pub fn is_binary(bytes: &[u8]) -> bool {
    if bytes.len() < HEADER + COUNT {
        return false;
    }
    let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let Some(expected) = count
        .checked_mul(TRIANGLE)
        .and_then(|body| body.checked_add(HEADER + COUNT))
    else {
        return false;
    };
    bytes.len() == expected
}

pub fn read(bytes: &[u8], name: &str) -> Result<ImportedScene> {
    let mesh = if is_binary(bytes) {
        read_binary(bytes)?
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| {
            anyhow::anyhow!(
                "this is neither a binary STL of the size its header claims nor readable text"
            )
        })?;
        read_ascii(text)?
    };
    let mut scene = ImportedScene::single(name, SourceFormat::Stl, mesh);
    scene.up = UpAxis::Z;
    scene.warn(
        "STL carries no materials and no texture coordinates, so the model came in as one \
         untextured surface",
    );
    if scene.is_empty() {
        bail!("this STL holds no triangles");
    }
    Ok(scene)
}

fn read_binary(bytes: &[u8]) -> Result<ImportedMesh> {
    let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let mut primitive = Primitive {
        positions: Vec::with_capacity(count * 3),
        indices: Vec::with_capacity(count * 3),
        ..Default::default()
    };
    let float =
        |at: usize| f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    for triangle in 0..count {
        let base = HEADER + COUNT + triangle * TRIANGLE + 12;
        for corner in 0..3 {
            let at = base + corner * 12;
            primitive
                .positions
                .push(Vec3::new(float(at), float(at + 4), float(at + 8)));
        }
        let first = (triangle * 3) as u32;
        primitive
            .indices
            .extend_from_slice(&[first, first + 1, first + 2]);
    }
    Ok(ImportedMesh {
        name: "Mesh".to_owned(),
        primitives: vec![primitive],
    })
}

fn read_ascii(text: &str) -> Result<ImportedMesh> {
    let mut primitive = Primitive::default();
    let mut corners = 0usize;
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("vertex") else {
            if line.starts_with("endloop") {
                ensure!(
                    corners == 3,
                    "a facet in this STL has {corners} vertices; every facet is a triangle"
                );
                let first = (primitive.positions.len() - 3) as u32;
                primitive
                    .indices
                    .extend_from_slice(&[first, first + 1, first + 2]);
                corners = 0;
            }
            continue;
        };
        let mut words = rest.split_whitespace();
        let mut number = || {
            words
                .next()
                .and_then(|word| word.parse::<f32>().ok())
                .ok_or_else(|| anyhow::anyhow!("a vertex in this STL is not three numbers"))
        };
        let point = Vec3::new(number()?, number()?, number()?);
        primitive.positions.push(point);
        corners += 1;
    }
    ensure!(corners == 0, "this STL ends part-way through a facet");
    Ok(ImportedMesh {
        name: "Mesh".to_owned(),
        primitives: vec![primitive],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary_cube_triangle() -> Vec<u8> {
        let mut bytes = vec![0u8; HEADER];
        bytes[..5].copy_from_slice(b"solid");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        for value in [
            0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    #[test]
    fn solid_header_binary_stl_detected() {
        let bytes = binary_cube_triangle();
        assert!(is_binary(&bytes), "the size is what decides, not the word");
        let scene = read(&bytes, "one").expect("reads");
        assert_eq!(scene.triangle_count(), 1);
    }

    #[test]
    fn ascii_facet_is_one_triangle() {
        let text = "\
solid thing
 facet normal 0 0 1
  outer loop
   vertex 0 0 0
   vertex 1 0 0
   vertex 0 1 0
  endloop
 endfacet
endsolid thing
";
        let scene = read(text.as_bytes(), "one").expect("reads");
        assert_eq!(scene.triangle_count(), 1);
        assert_eq!(scene.vertex_count(), 3);
    }

    #[test]
    fn truncated_ascii_facet_rejected() {
        let text = "facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n";
        assert!(read(text.as_bytes(), "bad").is_err());
    }
}
