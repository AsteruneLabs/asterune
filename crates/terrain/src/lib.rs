pub mod compose;
pub mod edit;
pub mod generate;
pub mod heightmap;
pub mod landscape;
pub mod noise;
pub mod query;
pub mod sculpt;
pub mod surface;
pub mod water;
mod wide;

use asterune_core_types::terrain::mesh::{COLLIDER_SIZE, CollisionMesh};

const _: () = assert!(
    COLLIDER_SIZE
        == compose::QUARTER * (1 << surface::COLLISION_LEVEL) as f32 * surface::CHUNK_CELLS as f32
);

inventory::submit! {
    asterune_core_types::terrain::TerrainAlgorithms {
        surface_height: query::surface_height,
        raycast: query::raycast,
        floors: query::floors,
        extents: query::extents,
        fills: query::fills,
        sample: query::sample,
        heights: landscape::heights,
        surface_spans: surface::surface_spans,
        collision_mesh: |field, at| {
            let id = surface::ChunkId::new(surface::COLLISION_LEVEL, at);
            let mesh = surface::mesh_chunk(field, id);
            let (positions, triangles) = surface::triangles(id, &mesh);
            CollisionMesh { positions, triangles }
        },
        lay: landscape::lay_heights,
        fill: edit::fill,
        sculpt: sculpt::sculpt,
        copy: edit::copy,
        paste: edit::paste,
        generate: generate::generate_with,
        replace_material: edit::replace_material,
        import_heightmap: heightmap::import,
        settle: water::settle,
        enliven: water::enliven,
        trace: generate::trace,
        landform: generate::landform_picture,
        decode_heightmap: heightmap::decode_heightmap,
        decode_colormap: heightmap::decode_colormap,
    }
}
