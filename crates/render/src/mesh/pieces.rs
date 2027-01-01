use glam::Vec3;

use super::Vertex;

const PIECE_TRIANGLES: usize = 128;

const LEAST_INDICES: usize = 4 * 3 * PIECE_TRIANGLES;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub first: u32,
    pub indices: u32,
    pub low: Vec3,
    pub high: Vec3,
}

pub fn pieces(vertices: &[Vertex], indices: &[u32]) -> Vec<Piece> {
    if indices.len() < LEAST_INDICES {
        return Vec::new();
    }
    let mut first = 0;
    indices
        .chunks(3 * PIECE_TRIANGLES)
        .map(|run| {
            let (low, high) = bounds(run.iter().map(|index| position(vertices, *index)));
            let piece = Piece {
                first,
                indices: run.len() as u32,
                low,
                high,
            };
            first += piece.indices;
            piece
        })
        .collect()
}

fn position(vertices: &[Vertex], index: u32) -> Vec3 {
    Vec3::from(vertices[index as usize].position)
}

fn bounds(points: impl Iterator<Item = Vec3>) -> (Vec3, Vec3) {
    points.fold(
        (Vec3::INFINITY, Vec3::NEG_INFINITY),
        |(low, high), point| (low.min(point), high.max(point)),
    )
}

pub fn arrange(vertices: &mut Vec<Vertex>, indices: &mut [u32]) {
    if indices.len() < LEAST_INDICES {
        return;
    }
    arrange_triangles(vertices, indices);
    let mut place = vec![u32::MAX; vertices.len()];
    let mut used = Vec::with_capacity(vertices.len());
    for index in indices {
        let place = &mut place[*index as usize];
        if *place == u32::MAX {
            *place = used.len() as u32;
            used.push(vertices[*index as usize]);
        }
        *index = *place;
    }
    *vertices = used;
}

pub fn arrange_triangles(vertices: &[Vertex], indices: &mut [u32]) {
    if indices.len() < LEAST_INDICES {
        return;
    }
    let mut placed: Vec<(Vec3, u32)> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(0..)
        .map(|(corners, triangle)| {
            let sum: Vec3 = corners.iter().map(|index| position(vertices, *index)).sum();
            (sum, triangle)
        })
        .collect();
    gather(&mut placed);
    let before = indices.to_vec();
    for (corners, (_, triangle)) in indices.as_chunks_mut::<3>().0.iter_mut().zip(&placed) {
        let from = 3 * *triangle as usize;
        corners.copy_from_slice(&before[from..from + 3]);
    }
}

fn gather(placed: &mut [(Vec3, u32)]) {
    const FEW: usize = 8;
    if placed.len() <= FEW {
        return;
    }
    let (low, high) = bounds(placed.iter().map(|(at, _)| *at));
    let way = (high - low).max_position();
    let half = placed.len() / 2;
    let cut = if placed.len() > PIECE_TRIANGLES {
        half.next_multiple_of(PIECE_TRIANGLES)
    } else {
        half
    };
    placed.select_nth_unstable_by(cut, |a, b| a.0[way].total_cmp(&b.0[way]));
    let (before, after) = placed.split_at_mut(cut);
    gather(before);
    gather(after);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = 48;

    fn scrambled_sheet() -> (Vec<Vertex>, Vec<u32>) {
        let row = SIDE + 1;
        let vertices = (0..row * row)
            .map(|at| Vertex {
                position: [at % row, at / row, 0].map(|step| step as f32 / SIDE as f32),
                ..Vertex::PLAIN
            })
            .collect();
        let quads = SIDE * SIDE;
        let indices = (0..quads)
            .map(|at| at * 1009 % quads)
            .flat_map(|quad| {
                let corner = quad / SIDE * row + quad % SIDE;
                [
                    [corner, corner + 1, corner + row],
                    [corner + 1, corner + row + 1, corner + row],
                ]
            })
            .flatten()
            .collect();
        (vertices, indices)
    }

    fn triangles(vertices: &[Vertex], indices: &[u32]) -> Vec<[[u32; 3]; 3]> {
        let mut triangles: Vec<_> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|corners| {
                [0, 1, 2].map(|at| vertices[corners[at] as usize].position.map(f32::to_bits))
            })
            .collect();
        triangles.sort_unstable();
        triangles
    }

    #[test]
    fn arranging_keeps_triangles_and_winding() {
        let (mut vertices, mut indices) = scrambled_sheet();
        let before = triangles(&vertices, &indices);
        let order = indices.clone();
        arrange(&mut vertices, &mut indices);
        assert_ne!(indices, order);
        assert_eq!(triangles(&vertices, &indices), before);
    }

    #[test]
    fn pieces_of_arranged_mesh_are_compact_and_complete() {
        let (mut vertices, mut indices) = scrambled_sheet();
        let area = |pieces: &[Piece]| -> f32 {
            pieces
                .iter()
                .map(|piece| (piece.high - piece.low).truncate().element_product())
                .sum()
        };
        assert!(
            area(&pieces(&vertices, &indices)) > 10.0,
            "scrambled, each piece spans most of the sheet"
        );
        arrange(&mut vertices, &mut indices);
        let pieces = pieces(&vertices, &indices);
        assert!((1.0..1.5).contains(&area(&pieces)), "{}", area(&pieces));
        let mut next = 0;
        for piece in &pieces {
            assert_eq!(piece.first, next);
            next += piece.indices;
            for index in &indices[piece.first as usize..next as usize] {
                let at = Vec3::from(vertices[*index as usize].position);
                assert!(at.cmpge(piece.low).all() && at.cmple(piece.high).all());
            }
        }
        assert_eq!(next as usize, indices.len());
    }

    #[test]
    fn small_meshes_are_not_split() {
        let (vertices, mut indices) = scrambled_sheet();
        indices.truncate(LEAST_INDICES - 3);
        let order = indices.clone();
        arrange_triangles(&vertices, &mut indices);
        assert_eq!(indices, order);
        assert!(pieces(&vertices, &indices).is_empty());
    }
}
