use std::sync::Arc;

use asterune_runtime::gui::{GuiLayerComponent, GuiObjectComponent, GuiObjectKind};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_runtime::reflection::UDimValue;

use crate::render::{Geometry, Gfx, GuiRenderData, ParticleBatcher, video_frames};

const WIDTH: u32 = 96;
const HEIGHT: u32 = 64;
const PICTURE: (u32, u32) = (50, 30);
const AT: (u32, u32) = (10, 12);

fn offset(offset: i32) -> UDimValue {
    UDimValue { scale: 0.0, offset }
}

fn screen() -> (InstanceArena, InstanceId) {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut gui = GuiObjectComponent::new(GuiObjectKind::VideoFrame);
    gui.position = [offset(AT.0 as i32), offset(AT.1 as i32)];
    gui.size = [offset(PICTURE.0 as i32), offset(PICTURE.1 as i32)];
    gui.border_size_pixel = 0;
    gui.video.as_mut().unwrap().asset = "asset://videos/game.mp4".into();
    let id = arena.allocate(
        ClassId::VideoFrame,
        "Game",
        InstanceComponent::GuiObject(gui),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    (arena, id)
}

fn colour(x: u32, y: u32, frame: u32) -> [u8; 4] {
    [(x * 5) as u8, (y * 8) as u8, (frame * 60 + 10) as u8, 255]
}

#[test]
fn ui_only_frame_displays_latest_image() {
    let Ok(mut gfx) = Gfx::new_offscreen(WIDTH, HEIGHT) else {
        eprintln!("skipping interface-only test: no compatible GPU adapter");
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let (arena, id) = screen();
    let draw = |gfx: &mut Gfx, data: &GuiRenderData| {
        gfx.render(
            std::iter::empty(),
            None,
            &particles,
            data,
            glam::Vec3::ZERO,
            glam::Mat4::IDENTITY,
            crate::render::effects::PostProcess::default(),
            None,
        )
        .expect("a frame")
        .expect("pixels")
    };
    // A frame with the world first: its passes are timed, and must not be
    // reported for the frames without it.
    draw(&mut gfx, &GuiRenderData::default());
    gfx.set_interface_only(true);
    for frame in 0..5 {
        let pixels: Vec<u8> = (0..PICTURE.1)
            .flat_map(|y| (0..PICTURE.0).flat_map(move |x| colour(x, y, frame)))
            .collect();
        video_frames::publish(
            id,
            Arc::new(asterune_video::Frame {
                pts: 0.0,
                width: PICTURE.0,
                height: PICTURE.1,
                pixels,
            }),
        );
        let data = GuiRenderData::from_arena(&arena, (WIDTH, HEIGHT), (0.0, 0.0, 0.0, 0.0));
        let shown = draw(&mut gfx, &data);
        for (x, y) in [(0, 0), (49, 0), (17, 13), (0, 29), (49, 29)] {
            let at = (((AT.1 + y) * WIDTH + AT.0 + x) * 4) as usize;
            let want = colour(x, y, frame);
            assert!(
                shown[at..at + 3]
                    .iter()
                    .zip(&want)
                    .all(|(got, want)| got.abs_diff(*want) <= 1),
                "frame {frame}, picture pixel ({x}, {y}): {:?}, not {want:?}",
                &shown[at..at + 4]
            );
        }
    }
    video_frames::retire(id);
    if let Some(timings) = gfx.gpu_pass_timings() {
        let interface = |name: &str| {
            crate::render::schedule::FRAME.iter().any(|spec| {
                spec.label == name && spec.stage == crate::render::graph::Stage::Interface
            })
        };
        let world: Vec<_> = timings
            .costliest()
            .into_iter()
            .filter(|(name, _)| !interface(name))
            .collect();
        assert!(world.is_empty(), "world passes ran: {world:?}");
    }
}
