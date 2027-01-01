use asterune_runtime::instance::GeometryComponent;
use asterune_runtime::instance::geometry::deform::{MeshDeformation, SkinBinding, SkinBone};
use asterune_runtime::instance::object::Shape;
use glam::{Quat, Vec3};

use crate::mesh::Vertex;
use crate::render::buffers;
use crate::render::geometry::skinning::GpuSkinning;
use crate::render::gfx::Gfx;

#[test]
fn gpu_skinning_matches_cpu_deform() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping skinning test: no compatible GPU adapter");
        return;
    };
    if !GpuSkinning::supported(&gfx.device) {
        eprintln!("skipping skinning test: no compute shaders");
        return;
    }
    let component = GeometryComponent::from_shape(Shape::Block, Vec3::new(4.0, 1.0, 1.0));
    let baked = component.baked();
    let mut deformation = MeshDeformation {
        bones: vec![
            SkinBone {
                name: "Upper".into(),
                rest_position: Vec3::ZERO,
                rest_rotation: Quat::IDENTITY,
            },
            SkinBone {
                name: "Lower".into(),
                rest_position: Vec3::new(2.0, 0.0, 0.0),
                rest_rotation: Quat::IDENTITY,
            },
        ],
        ..Default::default()
    };
    for (slot, position) in component.mesh().positions.iter().enumerate() {
        let lower = ((position.x + 2.0) / 4.0).clamp(0.0, 1.0);
        if slot == 0 {
            continue;
        }
        deformation.set_vertex_weights(slot, &[(0, 1.0 - lower), (1, lower)]);
    }
    let skin = deformation.skin_matrices(|name| match name {
        "Upper" => Some((Vec3::new(0.0, 0.5, 0.0), Quat::from_rotation_y(0.4))),
        "Lower" => Some((
            Vec3::new(1.5, 1.0, -0.5),
            Quat::from_rotation_z(1.2) * Quat::from_rotation_x(0.3),
        )),
        _ => None,
    });
    let scale = Vec3::new(0.5, 2.0, 1.0);
    let expected = deformation.deform(baked, scale, &skin);
    let binding = SkinBinding::new(&deformation, baked);

    let skinning = GpuSkinning::new(&gfx.device);
    let mut vertices = baked.vertices.to_vec();
    vertices[0].color = [0.0, 0.25, 0.5, 1.0];
    let source = skinning.source(&gfx, &vertices, &binding);
    let mesh = skinning.mesh(
        &gfx,
        &source,
        baked.vertices.len(),
        &baked.indices,
        skin.len(),
        baked.key,
        binding.key,
    );
    skinning.write_pose(&gfx, &mesh, &skin, scale);
    skinning.queue(&gfx, std::iter::once((1, &mesh)));

    let size = mesh.geometry.vbuf.size();
    let readback = buffers::readback(&gfx.device, "skinning_readback", size);
    let mut encoder = gfx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    gfx.pending_skinning.encode(&mut encoder);
    encoder.copy_buffer_to_buffer(&mesh.geometry.vbuf, 0, &readback, 0, size);
    gfx.queue.submit(Some(encoder.finish()));
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let bytes = readback
        .slice(..)
        .get_mapped_range()
        .expect("skinned vertices must map");
    let posed: &[Vertex] = bytemuck::cast_slice(&bytes);

    assert_eq!(posed.len(), expected.len());
    assert_eq!(posed[0].color, [0, 16384, 32768, 65535]);
    assert_eq!(posed[1].color, [65535; 4]);
    let mut moved = 0;
    for (index, (gpu, cpu)) in posed.iter().zip(&expected).enumerate() {
        let near = |a: [f32; 3], b: [f32; 3]| Vec3::from(a).distance(Vec3::from(b)) < 1e-4;
        assert!(
            near(gpu.position, cpu.position),
            "vertex {index}: {:?} vs {:?}",
            gpu.position,
            cpu.position
        );
        assert!(
            near(gpu.normal, cpu.normal),
            "normal {index}: {:?} vs {:?}",
            gpu.normal,
            cpu.normal
        );
        assert_eq!(gpu.uv, cpu.uv, "uv {index}");
        moved += usize::from(!near(cpu.position, baked.vertices[index].position));
    }
    assert!(moved > 0, "the pose moved nothing");
}

#[test]
fn gpu_skinning_preserves_previous_positions() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping skinning test: no compatible GPU adapter");
        return;
    };
    if !GpuSkinning::supported(&gfx.device) {
        eprintln!("skipping skinning test: no compute shaders");
        return;
    }
    let component = GeometryComponent::from_shape(Shape::Block, Vec3::new(2.0, 2.0, 2.0));
    let baked = component.baked();
    let mut deformation = MeshDeformation {
        bones: vec![SkinBone {
            name: "Only".into(),
            rest_position: Vec3::ZERO,
            rest_rotation: Quat::IDENTITY,
        }],
        ..Default::default()
    };
    for slot in 0..component.mesh().positions.len() {
        deformation.set_vertex_weights(slot, &[(0, 1.0)]);
    }
    let pose =
        |x: f32| deformation.skin_matrices(|_| Some((Vec3::new(x, 0.0, 0.0), Quat::IDENTITY)));
    let binding = SkinBinding::new(&deformation, baked);
    let skinning = GpuSkinning::new(&gfx.device);
    let source = skinning.source(&gfx, &baked.vertices, &binding);
    let mesh = skinning.mesh(
        &gfx,
        &source,
        baked.vertices.len(),
        &baked.indices,
        1,
        baked.key,
        binding.key,
    );
    let previous = mesh
        .geometry
        .previous
        .as_ref()
        .expect("skinned meshes keep them");
    let row = previous.row as usize;
    let frame = |skin: Option<Vec<glam::Mat4>>| -> (Vec<[f32; 4]>, Vec<Vertex>) {
        if let Some(skin) = skin {
            skinning.write_pose(&gfx, &mesh, &skin, Vec3::ONE);
            skinning.queue(&gfx, std::iter::once((1, &mesh)));
        }
        let texels = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * 16) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let vertices = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: mesh.geometry.vbuf.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gfx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        gfx.pending_skinning.encode(&mut encoder);
        encoder.copy_texture_to_buffer(
            previous.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &texels,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some((row * 16) as u32),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: row as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        encoder.copy_buffer_to_buffer(
            &mesh.geometry.vbuf,
            0,
            &vertices,
            0,
            mesh.geometry.vbuf.size(),
        );
        gfx.queue.submit(Some(encoder.finish()));
        texels.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        vertices.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let texels: Vec<[f32; 4]> =
            bytemuck::cast_slice(&texels.slice(..).get_mapped_range().expect("maps")).to_vec();
        let vertices: Vec<Vertex> =
            bytemuck::cast_slice(&vertices.slice(..).get_mapped_range().expect("maps")).to_vec();
        (texels, vertices)
    };
    let x_of = |texels: &[[f32; 4]], vertices: &[Vertex]| {
        (
            texels[0][0] - baked.vertices[0].position[0],
            vertices[0].position[0] - baked.vertices[0].position[0],
        )
    };
    let (texels, vertices) = frame(Some(pose(1.0)));
    let (before, now) = x_of(&texels, &vertices);
    assert!(
        (before - 1.0).abs() < 1e-4 && (now - 1.0).abs() < 1e-4,
        "first pose: {before} {now}"
    );
    let (texels, vertices) = frame(Some(pose(3.0)));
    let (before, now) = x_of(&texels, &vertices);
    assert!(
        (before - 1.0).abs() < 1e-4 && (now - 3.0).abs() < 1e-4,
        "second pose: {before} {now}"
    );
    let (texels, vertices) = frame(None);
    let (before, now) = x_of(&texels, &vertices);
    assert!(
        (before - 3.0).abs() < 1e-4 && (now - 3.0).abs() < 1e-4,
        "settled: {before} {now}"
    );
    let (texels, _) = frame(None);
    assert!((texels[0][0] - baked.vertices[0].position[0] - 3.0).abs() < 1e-4);
}
