use crate::render::GuiQuad;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::screenshots;

use super::temporal::{camera_at, offscreen, write_frame};

const FRAME: (u32, u32) = (96, 64);
const VIEW: [u32; 4] = [32, 8, 48, 40];

#[test]
fn view_picture_leaves_out_interface() {
    let Some(mut gfx) = offscreen(FRAME.0, FRAME.1) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [0.1, 0.9, 0.2, 1.0], [1.0; 2], false, 0);
    mesh.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.6, 0.2, -4.0)),
    );
    gfx.set_world_viewport(Some(VIEW.map(|value| value as f32)));
    let view_proj = perspective_reverse_z(1.0, VIEW[2] as f32 / VIEW[3] as f32, 0.1, 100.0);
    let draw = |gfx: &mut Gfx, gui: &GuiRenderData| {
        write_frame(gfx, &camera_at(view_proj));
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            gui,
            glam::Vec3::ZERO,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    };
    let bare = draw(&mut gfx, &GuiRenderData::default());
    let expected: Vec<u8> = (VIEW[1]..VIEW[1] + VIEW[3])
        .flat_map(|y| {
            let row = ((y * FRAME.0 + VIEW[0]) * 4) as usize;
            bare[row..row + VIEW[2] as usize * 4].to_vec()
        })
        .collect();
    assert!(
        expected.chunks(4).any(|pixel| pixel[1] > pixel[0] + 40),
        "the cube is in view"
    );

    let mut covering = GuiRenderData::default();
    covering.quads = vec![GuiQuad::new([0.0, 0.0, 96.0, 64.0], [1.0, 0.0, 0.0, 1.0])].into();
    let (send, taken) = std::sync::mpsc::channel();
    screenshots::request_view_picture(move |picture| send.send(picture).unwrap());
    let shown = draw(&mut gfx, &covering);
    assert_ne!(shown, bare, "the interface covers the window");
    let (width, height, pixels) = taken.try_recv().expect("taken with the frame").unwrap();
    assert_eq!((width, height), (VIEW[2], VIEW[3]));
    assert_eq!(pixels, expected);
}
