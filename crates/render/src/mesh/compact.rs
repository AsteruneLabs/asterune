use rustc_hash::FxHashMap;

use super::Vertex;

pub fn compact(vertices: &mut Vec<Vertex>, indices: &mut [u32]) {
    let mut unique = FxHashMap::default();
    let mut packed = Vec::with_capacity(vertices.len().min(indices.len()));
    let mut remap = vec![u32::MAX; vertices.len()];
    for index in indices {
        let slot = &mut remap[*index as usize];
        if *slot == u32::MAX {
            let vertex = vertices[*index as usize];
            let key: [u32; 12] = bytemuck::cast(vertex);
            *slot = *unique.entry(key).or_insert_with(|| {
                let next = packed.len() as u32;
                packed.push(vertex);
                next
            });
        }
        *index = *slot;
    }
    *vertices = packed;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_indexed_attributes_winding_and_seams() {
        let vertex = Vertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 1.0],
            ..Vertex::PLAIN
        };
        let mut vertices = vec![
            vertex,
            vertex,
            Vertex {
                uv: [1.0, 0.0],
                ..vertex
            },
            Vertex {
                normal: [0.0, -1.0, 0.0],
                ..vertex
            },
            vertex,
        ];
        let mut indices = vec![0, 2, 3, 1, 3, 2];
        let expanded: Vec<[u32; 12]> = indices
            .iter()
            .map(|i| bytemuck::cast(vertices[*i as usize]))
            .collect();
        compact(&mut vertices, &mut indices);
        assert_eq!(vertices.len(), 3, "duplicate and unused vertices disappear");
        assert_eq!(indices, [0, 1, 2, 0, 2, 1]);
        assert_eq!(
            expanded,
            indices
                .iter()
                .map(|i| bytemuck::cast(vertices[*i as usize]))
                .collect::<Vec<[u32; 12]>>()
        );
    }
}
