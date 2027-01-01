use std::rc::Rc;

use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::geometry::still_meshes::{List, StillCull};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::lighting::local_lights::pack_local_lights;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::{SURFACE_APPEARANCE, SURFACE_NORMAL, SurfaceBinding};

use super::temporal::{camera_at, offscreen, write_frame};

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;
const COLUMNS: usize = 20;
const ROWS: usize = 10;

struct Scene {
    gfx: Gfx,
    cube: Rc<Geometry>,
    particles: ParticleBatcher,
    meshes: Vec<GpuMesh>,
    glow_halo: f32,
    lamp: Option<effects::LocalLight>,
}

fn scene() -> Option<Scene> {
    let mut gfx = offscreen(WIDTH, HEIGHT)?;
    if !gfx.device.features().contains(StillCull::FEATURES) {
        eprintln!("skipping: this GPU cannot draw what its cull counted");
        return None;
    }
    gfx.world_variants.build_synchronously();
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(true);
    gfx.dynamic_opaque.enabled = false;
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mut meshes = vec![part(&gfx, &cube, [0.7, 0.7, 0.7, 1.0])];
    for index in 0..COLUMNS * ROWS {
        let shade = 0.2 + (index % 7) as f32 * 0.1;
        let mesh = part(&gfx, &cube, [shade, 0.9, 1.0 - shade, 1.0]);
        let x = (index % COLUMNS) as f32 * 0.4 - 3.8;
        let y = (index / COLUMNS) as f32 * 0.4 - 1.8;
        mesh.write_model(&gfx, placed(glam::Vec3::new(x, y, -8.0), 0.25));
        meshes.push(mesh);
    }
    let scene = Scene {
        gfx,
        cube,
        particles,
        meshes,
        glow_halo: 0.0,
        lamp: None,
    };
    scene.put_wall(0.0);
    Some(scene)
}

fn part(gfx: &Gfx, geometry: &Rc<Geometry>, color: [f32; 4]) -> GpuMesh {
    let mut mesh = GpuMesh::new(gfx, geometry.clone(), None, color, [1.0; 2], false, 0);
    mesh.static_shadow = true;
    mesh
}

fn placed(at: glam::Vec3, size: f32) -> glam::Mat4 {
    glam::Mat4::from_scale_rotation_translation(
        glam::Vec3::splat(size),
        glam::Quat::from_rotation_y(0.3),
        at,
    )
}

impl Scene {
    fn put_wall(&self, x: f32) {
        self.meshes[0].write_model(
            &self.gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(12.0, 8.0, 0.1),
                glam::Quat::IDENTITY,
                glam::Vec3::new(x, 0.0, -4.0),
            ),
        );
    }

    fn draw(&mut self, view: glam::Mat4, culled: bool) -> Vec<u8> {
        self.gfx.opaque_multi.borrow_mut().enabled = culled;
        let projection =
            perspective_reverse_z(1.0, WIDTH as f32 / HEIGHT as f32, 0.1, 100.0) * view;
        let eye = view.inverse().transform_point3(glam::Vec3::ZERO);
        let mut camera = camera_at(projection);
        if let Some(lamp) = self.lamp {
            let packed = pack_local_lights(&[(lamp, 0.05)], eye, true);
            self.gfx.write_local_lights(&packed.uniforms);
            self.gfx
                .write_point_shadow_casters(&packed.point_shadow_casters);
            camera.camera_pos = eye.extend(self.gfx.shadow_resolution()).to_array();
            camera.ambient = [0.1, 0.1, 0.1, 1.0];
            camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
            camera.local_shadow_matrices = packed.shadow_matrices;
            camera.local_meta = [1.0, self.gfx.shadow_distance(), 0.0, 0.0];
        }
        write_frame(&self.gfx, &camera);
        self.gfx
            .render(
                self.meshes.iter(),
                None,
                &self.particles,
                &GuiRenderData::default(),
                eye,
                projection,
                effects::PostProcess {
                    glow_halo: self.glow_halo,
                    ..Default::default()
                },
                None,
            )
            .expect("offscreen frame")
            .expect("pixels")
    }

    fn reference(&mut self, view: glam::Mat4) -> Vec<u8> {
        let held = self.gfx.still_meshes.take();
        let picture = self.draw(view, false);
        self.gfx.still_meshes.replace(held);
        picture
    }

    fn drawn(&self, list: List) -> u32 {
        self.gfx.still_meshes.borrow().drawn(&self.gfx, list).0
    }

    fn triangles(&self, list: List) -> u32 {
        self.gfx.still_meshes.borrow().drawn(&self.gfx, list).1
    }
}

#[track_caller]
fn assert_same(picture: &[u8], reference: &[u8], what: &str) {
    let differing = picture
        .chunks(4)
        .zip(reference.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(differing, 0, "{what}: {differing} pixels differ");
}

#[test]
fn hidden_still_meshes_are_not_drawn() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.draw(still, true);
    let picture = scene.draw(still, true);
    assert_eq!(scene.drawn(List::Visible), 1, "the wall alone");
    let next = scene.draw(still, true);
    assert_eq!(scene.drawn(List::Early), 1, "nor laid down first");
    let reference = scene.reference(still);
    assert_same(&picture, &reference, "behind the wall");
    assert_same(&next, &reference, "the frame after");
}

#[test]
fn secondary_view_keeps_held_still_meshes() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.draw(still, true);
    scene.draw(still, true);
    scene.gfx.set_secondary_view(true);
    scene.draw(still, true);
    scene.gfx.set_secondary_view(false);
    let picture = scene.draw(still, true);
    assert_eq!(scene.gfx.still_meshes.borrow().written, 0, "none rewritten");
    assert_eq!(scene.drawn(List::Early), 1, "the wall laid down first");
    assert_same(&picture, &scene.reference(still), "after the other view");
}

#[test]
fn revealed_still_meshes_are_drawn_same_frame() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    for _ in 0..2 {
        scene.draw(still, true);
    }
    scene.put_wall(100.0);
    let revealed = scene.draw(still, true);
    let cubes = (COLUMNS * ROWS) as u32;
    assert_eq!(scene.drawn(List::Late), cubes);
    assert_eq!(scene.drawn(List::Visible), cubes);
    let reference = scene.reference(still);
    assert_same(&revealed, &reference, "as the wall goes");
    let next = scene.draw(still, true);
    assert_eq!(scene.drawn(List::Early), cubes, "then laid down first");
    assert_eq!(scene.drawn(List::Late), 0);
    assert_same(&next, &reference, "the frame after");
}

#[test]
fn camera_rotation_skips_static_mesh_writes() {
    let Some(mut scene) = scene() else { return };
    scene.put_wall(6.0);
    scene.draw(glam::Mat4::IDENTITY, true);
    assert_eq!(
        scene.gfx.still_meshes.borrow().written,
        COLUMNS * ROWS + 1,
        "all held from the first frame"
    );
    scene.draw(glam::Mat4::IDENTITY, true);
    for step in 1..8 {
        let view = glam::Mat4::from_rotation_y(step as f32 * 0.45);
        let turned = scene.draw(view, true);
        assert_eq!(scene.gfx.still_meshes.borrow().written, 0);
        let reference = scene.reference(view);
        assert_same(&turned, &reference, "turned");
    }
    assert_eq!(scene.drawn(List::Visible), 0, "turned away from all of it");
}

#[test]
fn changed_still_meshes_rewrite_own_rows() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.put_wall(100.0);
    for _ in 0..2 {
        scene.draw(still, true);
    }
    let settled = scene.draw(still, true);
    assert_eq!(scene.gfx.still_meshes.borrow().written, 0);

    let check = |scene: &mut Scene, written: usize, what: &str| {
        let picture = scene.draw(still, true);
        assert_eq!(scene.gfx.still_meshes.borrow().written, written, "{what}");
        let reference = scene.reference(still);
        assert_same(&picture, &reference, what);
        assert_ne!(picture, settled, "{what}: shows");
    };
    scene.meshes[5].write_model(&scene.gfx, placed(glam::Vec3::new(0.2, 0.1, -5.0), 0.5));
    check(&mut scene, 1, "moved");
    scene.draw(still, true);

    let (vertices, indices) = mesh::cuboid(glam::Vec3::new(3.0, 0.5, 0.5));
    scene.meshes[40].geometry = Geometry::new(&scene.gfx, &vertices, &indices);
    check(&mut scene, 1, "reshaped");

    scene.meshes[60].set_hidden(true, false);
    check(&mut scene, 1, "hidden");
    scene.meshes[60].set_hidden(false, false);
    check(&mut scene, 1, "shown again");

    scene.meshes.remove(80);
    scene.meshes.remove(80);
    let joined = part(&scene.gfx, &scene.cube, [1.0, 0.1, 0.1, 1.0]);
    joined.write_model(&scene.gfx, placed(glam::Vec3::new(-0.4, 0.5, -5.0), 0.5));
    scene.meshes.push(joined);
    check(&mut scene, 2, "two gone and one new");
    assert_eq!(
        scene.gfx.still_meshes.borrow().counts().0,
        scene.meshes.len()
    );
}

fn large_sheet(gfx: &Gfx) -> GpuMesh {
    const SIDE: u32 = 64;
    let row = SIDE + 1;
    let mut vertices: Vec<mesh::Vertex> = (0..row * row)
        .map(|at| {
            let [x, y] = [at % row, at / row].map(|step| step as f32 / SIDE as f32 - 0.5);
            mesh::Vertex {
                position: [x * 10.0, y * 8.0, (x * 40.0).sin() * 0.05],
                normal: [0.0, 0.0, 1.0],
                ..mesh::Vertex::PLAIN
            }
        })
        .collect();
    let mut indices: Vec<u32> = (0..SIDE * SIDE)
        .flat_map(|quad| {
            let corner = quad / SIDE * row + quad % SIDE;
            [
                corner,
                corner + 1,
                corner + row,
                corner + 1,
                corner + row + 1,
                corner + row,
            ]
        })
        .collect();
    mesh::pieces::arrange(&mut vertices, &mut indices);
    let geometry = Geometry::in_pieces(gfx, &vertices, &indices);
    let sheet = part(gfx, &geometry, [0.9, 0.6, 0.2, 1.0]);
    sheet.write_model(gfx, glam::Mat4::from_translation(-glam::Vec3::Z * 10.0));
    sheet
}

#[test]
fn large_static_mesh_supports_partial_culling() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    let sheet = large_sheet(&scene.gfx);
    let whole = sheet.geometry.index_count / 3;
    scene.meshes.truncate(1);
    scene.meshes.push(sheet);
    for index in 0..200 {
        let cube = part(&scene.gfx, &scene.cube, [1.0; 4]);
        cube.write_model(
            &scene.gfx,
            placed(glam::Vec3::new(index as f32, 0.0, 50.0), 0.5),
        );
        scene.meshes.push(cube);
    }
    scene.put_wall(100.0);
    for _ in 0..2 {
        scene.draw(still, true);
    }
    assert_eq!(scene.triangles(List::Visible), whole);
    assert_eq!(
        scene.drawn(List::Visible),
        1,
        "what is whole is drawn as one"
    );

    scene.put_wall(-6.0);
    let covered = scene.draw(still, true);
    let next = scene.draw(still, true);
    let drawn = scene.triangles(List::Visible) - 12;
    assert!(
        (whole / 2..whole * 3 / 4).contains(&drawn),
        "{drawn} of {whole} triangles"
    );
    let reference = scene.reference(still);
    assert_same(&covered, &reference, "half hidden");
    assert_same(&next, &reference, "the frame after");

    scene.put_wall(100.0);
    let revealed = scene.draw(still, true);
    assert_eq!(scene.triangles(List::Visible), whole);
    let reference = scene.reference(still);
    assert_same(&revealed, &reference, "revealed");
}

#[test]
fn static_mesh_replacement_removes_old_chunks() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.put_wall(100.0);
    let sheet = large_sheet(&scene.gfx);
    scene.meshes.push(sheet);
    scene.draw(still, true);
    let cubes = scene.meshes.len() as u32 - 2;
    let replaced = scene.meshes.last_mut().unwrap();
    replaced.geometry = Rc::clone(&scene.cube);
    replaced.write_model(
        &scene.gfx,
        glam::Mat4::from_translation(glam::Vec3::Z * 50.0),
    );
    for _ in 0..2 {
        scene.draw(still, true);
    }
    assert_eq!(scene.triangles(List::Visible), cubes * 12);
    let sheet = large_sheet(&scene.gfx);
    let whole = sheet.geometry.index_count / 3;
    scene.meshes.push(sheet);
    let picture = scene.draw(still, true);
    assert_eq!(scene.triangles(List::Visible), cubes * 12 + whole);
    let reference = scene.reference(still);
    assert_same(&picture, &reference, "a new sheet");
}

fn lamp(at: glam::Vec3, range: f32) -> effects::LocalLight {
    effects::LocalLight {
        position: at,
        color: glam::Vec3::ONE,
        brightness: 4.0,
        range,
        shadows: true,
        source_radius: 0.02,
        ..Default::default()
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn static_mesh_shadows_match_individual_draws() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.put_wall(100.0);
    let sheet = large_sheet(&scene.gfx);
    scene.meshes.push(sheet);
    let flags = SURFACE_APPEARANCE | (2 << 6) | (16384 << 8);
    let texels: Vec<u8> = [0, 255, 255, 0]
        .into_iter()
        .flat_map(|alpha| [200, 200, 200, alpha])
        .collect();
    let colour = Rc::new(scene.gfx.upload_texture(&texels, 2));
    for mesh in scene.meshes.iter_mut().skip(1).step_by(3).take(60) {
        mesh.set_surface_maps(&scene.gfx, Some(&colour), None, None, None, flags);
        mesh.rewrite(&scene.gfx);
    }
    let map = |scene: &Scene| scene.gfx.point_shadows.read_layers(&scene.gfx, 1);
    for x in [-1.0, 0.5, 2.0] {
        scene.lamp = Some(lamp(glam::Vec3::new(x, 0.3, -6.0), 6.0));
        scene.draw(still, true);
        scene.gfx.point_shadows.invalidate();
        scene.draw(still, true);
        let batched = map(&scene);
        scene.gfx.point_shadows.invalidate();
        scene.reference(still);
        let single = map(&scene);
        assert!(batched == single, "lamp at {x}");
        let empty = batched.iter().filter(|depth| **depth == 1.0).count();
        assert!(
            (1..batched.len() * 19 / 20).contains(&empty),
            "lamp at {x}: {empty} of {} texels see nothing",
            batched.len()
        );
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn lamp_lighting_only_hidden_cubes_is_unseen() {
    let Some(mut scene) = scene() else { return };
    let still = glam::Mat4::IDENTITY;
    scene.gfx.set_frame_seconds(1.0 / 30.0);
    scene.lamp = Some(lamp(glam::Vec3::new(0.0, 0.0, -7.0), 1.5));
    let seconds = |scene: &mut Scene, frames| {
        for _ in 0..frames {
            scene.draw(still, true);
        }
    };
    seconds(&mut scene, 30);
    assert!(scene.gfx.point_shadows.unseen(0), "behind the wall");
    scene.put_wall(100.0);
    seconds(&mut scene, 10);
    assert!(!scene.gfx.point_shadows.unseen(0), "the wall gone");
    scene.put_wall(0.0);
    seconds(&mut scene, 30);
    assert!(scene.gfx.point_shadows.unseen(0), "the wall back");
}

/// A mesh can be nearer than anything the pyramid holds over its rectangle by
/// no more than rounding: a wall seen square on must not hide itself.
#[test]
fn viewport_filling_static_mesh_survives_culling() {
    let Some(mut scene) = scene() else { return };
    for distance in [0.7_f32, 3.9, 37.0, 90.0] {
        scene.meshes[0].write_model(
            &scene.gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(400.0, 400.0, 0.1),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -distance),
            ),
        );
        for _ in 0..4 {
            scene.draw(glam::Mat4::IDENTITY, true);
            assert!(scene.drawn(List::Visible) >= 1, "{distance} m off");
        }
    }
}

#[test]
fn cutout_and_neon_still_meshes_match_individual_draws() {
    let Some(mut scene) = scene() else { return };
    scene.glow_halo = 1.0;
    let flags = SURFACE_APPEARANCE | SURFACE_NORMAL | (2 << 6) | (16384 << 8);
    let maps = |rgb: [u8; 3], key: u64| {
        let texels: Vec<u8> = [0, 255, 255, 0]
            .into_iter()
            .flat_map(|alpha| [rgb[0], rgb[1], rgb[2], alpha])
            .collect();
        Rc::new(SurfaceBinding {
            color: Some(Rc::new(scene.gfx.upload_texture(&texels, 2))),
            normal: Some(Rc::new(scene.gfx.upload_texture(&[140, 120, 250, 255], 1))),
            surface: None,
            emissive: None,
            flags,
            key,
        })
    };
    let cutouts = [maps([255, 80, 20], 1), maps([20, 80, 255], 2)];
    for (index, mesh) in scene.meshes.iter_mut().enumerate().skip(1) {
        if index % 3 == 0 {
            let maps = &cutouts[index / 3 % 2];
            mesh.set_surface_maps(
                &scene.gfx,
                maps.color.as_deref(),
                maps.normal.as_deref(),
                None,
                None,
                flags,
            );
            mesh.surface_residency = Some(maps.clone());
        } else if index % 3 == 1 {
            mesh.set_material_slot(2, 0);
        }
        mesh.rewrite(&scene.gfx);
    }
    for wall in [-6.0, -6.0, -6.0, 100.0, 100.0, 100.0] {
        scene.put_wall(wall);
        let picture = scene.draw(glam::Mat4::IDENTITY, true);
        assert_eq!(scene.gfx.still_meshes.borrow().counts().1, 3, "groups");
        assert!(scene.gfx.still_meshes.borrow().glows());
        let reference = scene.reference(glam::Mat4::IDENTITY);
        assert_same(&picture, &reference, &format!("wall at {wall}"));
    }
    scene.glow_halo = 0.0;
    let unlit = scene.draw(glam::Mat4::IDENTITY, true);
    scene.glow_halo = 1.0;
    assert_ne!(scene.draw(glam::Mat4::IDENTITY, true), unlit, "they glow");
}
