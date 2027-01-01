use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
use asterune_runtime::instance::object::Shape;
use glam::Vec3;

use super::temporal::offscreen;
use crate::mesh;
use crate::render::geometry::entity_meshes::EntityMeshes;
use crate::render::geometry::mesh::Geometry;
use crate::render::gfx::Gfx;
use crate::render::particles::gpu_particles::GpuParticles;
use crate::settings::TestQuality;

fn pipelines(gfx: &Gfx) -> [isize; 2] {
    gfx.queue.submit([]);
    gfx.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let hal = gfx.device.get_internal_counters().hal;
    [&hal.compute_pipelines, &hal.render_pipelines].map(|counter| counter.read())
}

fn use_everything(gfx: &mut Gfx) {
    assert!(gfx.ready_gpu_particles());

    let mut camera = gfx.frame_camera.get();
    camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
    gfx.frame_camera.set(camera);
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &[], None, None);
    gfx.queue.submit(Some(encoder.finish()));
    assert!(gfx.dynamic_gi.generation() > 0, "GI ran");

    let mut entities = Entities::new();
    let asset = entities
        .meshes_mut()
        .intern(MeshAsset::shape(Shape::Block, Vec3::ONE, [1.0; 3]));
    entities
        .world_mut()
        .spawn((Transform::at(Vec3::ZERO), Mesh { asset, variant: 0 }));
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let cube = Geometry::new(gfx, &vertices, &indices);
    gfx.sync_entity_meshes(&entities, None, |_, _| vec![cube.clone().into()]);
    assert!(gfx.entity_meshes.is_some());
}

fn renderer() -> Option<Gfx> {
    let gfx = offscreen(64, 64)?;
    let able = GpuParticles::supported(&gfx.device)
        && gfx.gpu_cull.is_some()
        && EntityMeshes::supported(&gfx.device, true);
    if !able {
        eprintln!("skipping first frame pipelines: the device lacks GPU culling or particles");
    }
    able.then_some(gfx)
}

#[test]
fn first_use_compiles_no_pipelines() {
    let _quality = TestQuality::new("high");
    let Some(mut gfx) = renderer() else {
        return;
    };
    let built = pipelines(&gfx);
    use_everything(&mut gfx);
    assert_eq!(pipelines(&gfx), built);
}

#[test]
fn low_quality_defers_pipeline_compilation() {
    let quality = TestQuality::new("low");
    let Some(mut gfx) = renderer() else {
        return;
    };
    let [compute, render] = pipelines(&gfx);
    quality.set("high");
    use_everything(&mut gfx);
    let raised = pipelines(&gfx);
    assert!(raised[0] >= compute + 11, "{compute} to {}", raised[0]);
    assert!(raised[1] > render, "{render} to {}", raised[1]);
}
