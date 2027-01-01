use asterune_core_types::terrain::{TerrainComponent, TerrainMaterial};
use glam::{IVec2, Mat4, Vec3};

use super::temporal::{camera_at, offscreen, write_frame};
use crate::mesh;
use crate::render::{
    Geometry, GuiRenderData, ParticleBatcher, TerrainScene, effects, orthographic_reverse_z,
};

#[test]
fn relief_leaves_no_holes_in_dense_ground() {
    let Some(mut gfx) = offscreen(256, 256) else {
        return;
    };
    assert!(crate::settings::current().profile().terrain_relief > 0.0);
    gfx.set_temporal_accumulation(false);
    let mut terrain = TerrainComponent::default();
    asterune_terrain::landscape::flat(
        &mut terrain.field,
        IVec2::splat(-64),
        IVec2::splat(64),
        0.0,
        TerrainMaterial::from_name("Plastic").unwrap(),
    );
    let eye = Vec3::Y * 2.0;
    let mut ground = TerrainScene::new();
    while ground.sync(&gfx, Some(&terrain), eye) || ground.meshing() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let view = orthographic_reverse_z(-32.0, 32.0, -32.0, 32.0, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(Vec3::Y * 40.0, Vec3::ZERO, Vec3::Z);
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let mut shot = |ground: Option<&TerrainScene>, view: Mat4| {
        write_frame(&gfx, &camera_at(view));
        gfx.render_with_terrain(
            std::iter::empty(),
            None,
            ground,
            &particles,
            &GuiRenderData::default(),
            eye,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    let empty = shot(None, view);
    let covered = shot(Some(&ground), view);
    let holes = covered
        .chunks(4)
        .zip(empty.chunks(4))
        .filter(|(ground, sky)| ground == sky)
        .count();
    assert_eq!(holes, 0, "pixels show what is behind the ground");
}
