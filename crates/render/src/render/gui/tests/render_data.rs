use asterune_runtime::gui::{
    GuiClipMask, GuiClipRect, GuiLayerComponent, GuiObjectComponent, GuiObjectKind, PaintTarget,
    SceneProperties, TextProperties, TextXAlignment, TextYAlignment,
};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_runtime::reflection::UDimValue;
use asterune_text::GuiFontFace;

use asterune_runtime::World;
use asterune_text as text_metrics;

use crate::panel_draw::PanelImage;
use crate::render::Gfx;
use crate::render::glyph::vector;
use crate::render::gui::expand::{image_pieces, prepare_instances};
use crate::render::gui::ramps::{RAMP_WIDTH, bake};
use crate::render::gui::render_data::{
    WorldLayerCamera, collect_world_layer_layouts, collect_world_surfaces,
};
use crate::render::gui::types::{
    GuiFocusRing, GuiGradient, GuiGradientKind, GuiGradientStop, GuiImageFit, GuiInteraction,
    GuiQuad, GuiRenderData, GuiSlice, GuiStroke, GuiSurface, GuiTextRun,
};
use crate::render::gui_images::GuiImageSlot;

#[test]
fn image_and_stroke_render_data() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut image = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    image.size = [
        UDimValue {
            scale: 0.0,
            offset: 64,
        },
        UDimValue {
            scale: 0.0,
            offset: 32,
        },
    ];
    image.background_transparency = 1.0;
    image.border_size_pixel = 0;
    let image_props = image.image.as_mut().unwrap();
    image_props.image = "asterune://icon/chat".to_owned();
    image_props.image_color = [0.25, 0.75, 1.0];
    image_props.image_transparency = 0.25;
    let image_id = arena.allocate(
        ClassId::ImageLabel,
        "Image",
        InstanceComponent::GuiObject(image),
    );
    arena.set_parent(image_id, Some(screen)).unwrap();

    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.position = [
        UDimValue {
            scale: 0.0,
            offset: 0,
        },
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
    ];
    label.size = [
        UDimValue {
            scale: 0.0,
            offset: 120,
        },
        UDimValue {
            scale: 0.0,
            offset: 30,
        },
    ];
    label.background_transparency = 1.0;
    label.border_size_pixel = 0;
    let text = label.text.as_mut().unwrap();
    text.text = "Stroke".to_owned();
    text.text_stroke_transparency = 0.0;
    let label_id = arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(label_id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.quads.len(), 1);
    assert_eq!(data.quads[0].rect, [0.0, 0.0, 64.0, 32.0]);
    assert_eq!(data.quads[0].color[3], 0.75);
    assert_eq!(
        data.quads[0].surface,
        GuiSurface::Vector { icon: 0 },
        "the chat icon is the first bundled vector"
    );
    assert_eq!(data.text_runs.len(), 5);
    assert!(data.text_runs.iter().all(|run| run.text == "Stroke"));
}

fn one_image_arena(content: &str, slice: bool) -> InstanceArena {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut image = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    image.size = [
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
        UDimValue {
            scale: 0.0,
            offset: 50,
        },
    ];
    image.background_transparency = 1.0;
    image.border_size_pixel = 0;
    let props = image.image.as_mut().unwrap();
    props.image = content.to_owned();
    props.image_rect_offset = [4.0, 8.0];
    props.image_rect_size = [16.0, 32.0];
    if slice {
        props.scale_type = 1;
        props.slice_center = [10.0, 10.0, 22.0, 22.0];
    }
    let id = arena.allocate(
        ClassId::ImageLabel,
        "Picture",
        InstanceComponent::GuiObject(image),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    arena
}

#[test]
fn project_image_emits_quad_with_uv_rect() {
    let arena = one_image_arena("asset://images/ui/logo.png", false);
    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.images, vec!["asset://images/ui/logo.png".to_owned()]);
    assert_eq!(data.quads.len(), 1);
    assert_eq!(data.quads[0].uv_rect, [4.0, 8.0, 16.0, 32.0]);
    assert_eq!(
        data.quads[0].surface,
        GuiSurface::Image {
            image: 0,
            slice: None,
            pixelated: false,
            fit: GuiImageFit::Stretch,
        }
    );
}

#[test]
fn video_displays_poster_until_first_frame() {
    use crate::render::video_frames;
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut gui = GuiObjectComponent::new(GuiObjectKind::VideoFrame);
    gui.size = [
        UDimValue {
            scale: 0.0,
            offset: 160,
        },
        UDimValue {
            scale: 0.0,
            offset: 90,
        },
    ];
    let video = gui.video.as_mut().unwrap();
    video.asset = "asset://videos/intro.mp4".into();
    video.position = 2.5;
    video.scale_type = 3;
    video.resample_mode = 1;
    video.color = [1.0, 0.5, 0.5];
    let id = arena.allocate(
        ClassId::VideoFrame,
        "Video",
        InstanceComponent::GuiObject(gui),
    );
    arena.set_parent(id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        data.images,
        vec!["asterune://video-still/2500/asset://videos/intro.mp4".to_owned()]
    );
    let picture = data
        .quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Image { .. }))
        .expect("the video is drawn over its background");
    assert_eq!(
        picture.surface,
        GuiSurface::Image {
            image: 0,
            slice: None,
            pixelated: true,
            fit: GuiImageFit::Fit,
        }
    );
    assert_eq!(&picture.color[..3], &[1.0, 0.5, 0.5]);

    video_frames::publish(
        id,
        std::sync::Arc::new(asterune_video::Frame {
            pts: 2.5,
            width: 2,
            height: 2,
            pixels: vec![255; 16],
        }),
    );
    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    video_frames::retire(id);
    assert_eq!(data.images, vec![video_frames::live_content(id)]);
}

#[test]
fn external_image_rejected() {
    for content in [
        "https://tracker.example/pixel.png",
        "file:///etc/passwd",
        "/tmp/x.png",
    ] {
        let arena = one_image_arena(content, false);
        let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
        assert!(data.images.is_empty(), "{content}");
        assert!(data.quads.is_empty(), "{content}");
    }
}

#[test]
fn image_atlas_mapping() {
    let quad = GuiQuad {
        uv_rect: [0.0; 4],
        surface: GuiSurface::Image {
            image: 0,
            slice: None,
            pixelated: false,
            fit: GuiImageFit::Stretch,
        },
        ..GuiQuad::new([10.0, 20.0, 100.0, 50.0], [1.0; 4])
    };
    assert!(image_pieces(&quad, None, None, GuiImageFit::Stretch).is_empty());
    let slot = GuiImageSlot {
        uv: [0.5, 0.25, 0.25, 0.125],
        size: [64.0, 32.0],
        layer: 0,
    };
    let pieces = image_pieces(&quad, Some(&slot), None, GuiImageFit::Stretch);
    assert_eq!(
        pieces,
        vec![([10.0, 20.0, 100.0, 50.0], [0.5, 0.25, 0.25, 0.125])]
    );
    let cropped = GuiQuad {
        uv_rect: [32.0, 0.0, 32.0, 16.0],
        ..quad
    };
    let pieces = image_pieces(&cropped, Some(&slot), None, GuiImageFit::Stretch);
    assert_eq!(pieces[0].1, [0.625, 0.25, 0.125, 0.0625]);
}

#[test]
fn native_size_image_aligns_to_pixel_grid() {
    let slot = GuiImageSlot {
        uv: [0.0, 0.0, 0.5, 0.25],
        size: [640.0, 360.0],
        layer: 0,
    };
    let quad = GuiQuad {
        uv_rect: [0.0; 4],
        ..GuiQuad::new([100.3, 50.8, 640.6, 359.6], [1.0; 4])
    };
    let pieces = image_pieces(&quad, Some(&slot), None, GuiImageFit::Stretch);
    assert_eq!(pieces, vec![([101.0, 51.0, 640.0, 360.0], slot.uv)]);
    let scaled = GuiQuad {
        uv_rect: [0.0; 4],
        ..GuiQuad::new([100.3, 50.6, 320.0, 180.0], [1.0; 4])
    };
    let pieces = image_pieces(&scaled, Some(&slot), None, GuiImageFit::Stretch);
    assert_eq!(pieces[0].0, [100.3, 50.6, 320.0, 180.0]);
    let turned = GuiQuad {
        rotation_degrees: 90.0,
        ..quad
    };
    let pieces = image_pieces(&turned, Some(&slot), None, GuiImageFit::Stretch);
    assert_eq!(pieces[0].0, turned.rect);
}

#[test]
fn image_fit_crop_and_tile() {
    let slot = GuiImageSlot {
        uv: [0.0, 0.0, 1.0, 1.0],
        size: [200.0, 100.0],
        layer: 2,
    };
    let quad = GuiQuad {
        uv_rect: [0.0; 4],
        ..GuiQuad::new([0.0, 0.0, 100.0, 100.0], [1.0; 4])
    };
    let fit = image_pieces(&quad, Some(&slot), None, GuiImageFit::Fit);
    assert_eq!(fit, vec![([0.0, 25.0, 100.0, 50.0], [0.0, 0.0, 1.0, 1.0])]);
    let crop = image_pieces(&quad, Some(&slot), None, GuiImageFit::Crop);
    assert_eq!(
        crop,
        vec![([0.0, 0.0, 100.0, 100.0], [0.25, 0.0, 0.5, 1.0])]
    );
    let tiles = image_pieces(&quad, Some(&slot), None, GuiImageFit::Tile([40.0, 50.0]));
    assert_eq!(tiles.len(), 6, "three across (the last cut), two down");
    assert_eq!(tiles[0], ([0.0, 0.0, 40.0, 50.0], [0.0, 0.0, 1.0, 1.0]));
    assert_eq!(tiles[2], ([80.0, 0.0, 20.0, 50.0], [0.0, 0.0, 0.5, 1.0]));
    let many = image_pieces(&quad, Some(&slot), None, GuiImageFit::Tile([0.01, 0.01]));
    assert!(many.len() <= 4096 + 200, "{} tiles", many.len());
}

#[test]
fn nine_slice_preserves_corners() {
    let slot = GuiImageSlot {
        uv: [0.0, 0.0, 1.0, 1.0],
        size: [32.0, 32.0],
        layer: 0,
    };
    let quad = GuiQuad {
        uv_rect: [0.0; 4],
        ..GuiQuad::new([0.0, 0.0, 200.0, 100.0], [1.0; 4])
    };
    let slice = GuiSlice {
        center: [10.0, 10.0, 22.0, 22.0],
        scale: 1.0,
    };
    let pieces = image_pieces(&quad, Some(&slot), Some(slice), GuiImageFit::Stretch);
    assert_eq!(pieces.len(), 9);
    assert_eq!(pieces[0].0, [0.0, 0.0, 10.0, 10.0]);
    assert_eq!(pieces[0].1, [0.0, 0.0, 10.0 / 32.0, 10.0 / 32.0]);
    assert_eq!(pieces[4].0, [10.0, 10.0, 180.0, 80.0]);
    assert_eq!(pieces[8].0, [190.0, 90.0, 10.0, 10.0]);

    let small = GuiQuad {
        ..GuiQuad::new([0.0, 0.0, 10.0, 10.0], [1.0; 4])
    };
    let pieces = image_pieces(
        &GuiQuad {
            uv_rect: [0.0; 4],
            ..small
        },
        Some(&slot),
        Some(slice),
        GuiImageFit::Stretch,
    );
    for (rect, _) in &pieces {
        assert!(
            rect[0] + rect[2] <= 10.0 + 1e-4 && rect[1] + rect[3] <= 10.0 + 1e-4,
            "{rect:?}"
        );
    }
}

#[test]
fn icon_content_id_tags_quad() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut image = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    image.size = [
        UDimValue {
            scale: 0.0,
            offset: 24,
        },
        UDimValue {
            scale: 0.0,
            offset: 24,
        },
    ];
    image.background_transparency = 1.0;
    image.border_size_pixel = 0;
    let props = image.image.as_mut().unwrap();
    props.image = "asterune://icon/chat".to_owned();
    let image_id = arena.allocate(
        ClassId::ImageLabel,
        "Icon",
        InstanceComponent::GuiObject(image),
    );
    arena.set_parent(image_id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.quads.len(), 1);
    let icon =
        vector::vector_index("chat").expect("the bundled chat icon must have a vector source");
    assert_eq!(
        data.quads[0].surface,
        GuiSurface::Vector { icon },
        "a known icon content id resolves to the vector it is authored as, \
             not yet to a raster: the raster depends on the size the quad lands \
             at, which this pass does not know"
    );
}

#[test]
fn custom_focus_ring_overlays_element() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut adornment = GuiObjectComponent::new(GuiObjectKind::Frame);
    adornment.position = [
        UDimValue {
            scale: 0.0,
            offset: -2,
        },
        UDimValue {
            scale: 0.0,
            offset: -2,
        },
    ];
    adornment.size = [
        UDimValue {
            scale: 1.0,
            offset: 4,
        },
        UDimValue {
            scale: 1.0,
            offset: 4,
        },
    ];
    adornment.background_color = [1.0, 0.0, 0.0];
    adornment.border_size_pixel = 0;
    let adornment = arena.allocate(
        ClassId::Frame,
        "Selection",
        InstanceComponent::GuiObject(adornment),
    );

    let mut button = GuiObjectComponent::new(GuiObjectKind::TextButton);
    button.size = [
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
    ];
    button.background_transparency = 1.0;
    button.border_size_pixel = 0;
    button.text.as_mut().unwrap().text.clear();
    button.focus.ring = Some(adornment);
    let button = arena.allocate(
        ClassId::TextButton,
        "Button",
        InstanceComponent::GuiObject(button),
    );
    arena.set_parent(button, Some(screen)).unwrap();

    let layouts =
        crate::render::gui_input::collect_gui_layouts(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let data = GuiRenderData::from_screen_and_world_layouts(&arena, &layouts, &[], ring_on(button));
    assert_eq!(data.quads.len(), 1);
    assert_eq!(data.quads[0].rect, [-2.0, -2.0, 104.0, 44.0]);
    assert!(data.quads[0].color[0] > data.quads[0].color[1]);
}

fn ring_on(target: u64) -> GuiInteraction {
    GuiInteraction {
        focus_ring: Some(GuiFocusRing {
            target,
            color: [0.0, 0.5, 1.0],
            thickness: 2.0,
        }),
        ..GuiInteraction::default()
    }
}

fn ring_stroke(quad: &GuiQuad) -> Option<GuiStroke> {
    match quad.surface {
        GuiSurface::Shape { stroke } if quad.color[3] == 0.0 => Some(stroke),
        _ => None,
    }
}

#[test]
fn focus_ring_outlines_element_or_insets_active_row() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let sized = |kind, w, h| {
        let mut gui = GuiObjectComponent::new(kind);
        gui.size = [
            UDimValue {
                scale: 0.0,
                offset: w,
            },
            UDimValue {
                scale: 0.0,
                offset: h,
            },
        ];
        gui
    };
    let mut button = sized(GuiObjectKind::TextButton, 100, 40);
    button.corner_radius = 6.0;
    let button = arena.allocate(
        ClassId::TextButton,
        "Button",
        InstanceComponent::GuiObject(button),
    );
    arena.set_parent(button, Some(screen)).unwrap();
    let layouts =
        crate::render::gui_input::collect_gui_layouts(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let plain = GuiRenderData::from_screen_and_world_layouts(
        &arena,
        &layouts,
        &[],
        GuiInteraction::default(),
    );
    let ringed =
        GuiRenderData::from_screen_and_world_layouts(&arena, &layouts, &[], ring_on(button));
    assert_eq!(
        ringed.quads.len(),
        plain.quads.len() + 1,
        "one quad more, drawn last"
    );
    let ring = ringed.quads.last().unwrap();
    let stroke = ring_stroke(ring).expect("a stroke with no fill");
    assert_eq!(ring.rect, [0.0, 0.0, 100.0, 40.0]);
    assert_eq!(ring.corner_radii, [6.0; 4], "it follows the corners");
    assert_eq!(
        (stroke.thickness, stroke.center),
        (2.0, 3.0),
        "2 pixels out, 2 thick"
    );
    assert_eq!(stroke.color, [0.0, 0.5, 1.0, 1.0]);

    if let Some(node) = arena.get_mut(button)
        && let InstanceComponent::GuiObject(gui) = &mut node.component
    {
        gui.focus.show_ring = false;
    }
    let layouts =
        crate::render::gui_input::collect_gui_layouts(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let none = GuiRenderData::from_screen_and_world_layouts(&arena, &layouts, &[], ring_on(button));
    assert_eq!(none.quads.len(), plain.quads.len());

    let list = arena.allocate(
        ClassId::Frame,
        "List",
        InstanceComponent::GuiObject(sized(GuiObjectKind::Frame, 200, 200)),
    );
    arena.set_parent(list, Some(screen)).unwrap();
    let mut row = sized(GuiObjectKind::Frame, 200, 24);
    row.position[1].offset = 48;
    let row = arena.allocate(ClassId::Frame, "Row", InstanceComponent::GuiObject(row));
    arena.set_parent(row, Some(list)).unwrap();
    if let Some(node) = arena.get_mut(list)
        && let InstanceComponent::GuiObject(gui) = &mut node.component
    {
        gui.focus.focusable = true;
        gui.focus.active_descendant = Some(row);
    }
    let layouts =
        crate::render::gui_input::collect_gui_layouts(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let data = GuiRenderData::from_screen_and_world_layouts(&arena, &layouts, &[], ring_on(list));
    let ring = data.quads.last().unwrap();
    let stroke = ring_stroke(ring).unwrap();
    assert_eq!(ring.rect, [0.0, 48.0, 200.0, 24.0]);
    assert_eq!(stroke.center, -2.0, "1 pixel in");
}

#[test]
fn billboard_gui_projects_to_screen() {
    let mut world = World::new();
    let part = world.spawn(asterune_runtime::world_api::Object::block());
    let world_root = world.world_root_id();
    world
        .try_set_instance_parent(part, Some(world_root))
        .unwrap();
    {
        let pose = asterune_runtime::instance::object::Pose::new(
            glam::Vec3::new(0.0, 0.0, -10.0),
            world.world_pose(part).unwrap().rotation,
        );
        world.instances_mut().set_world_frame(part, pose);
    }
    world
        .object_mut(part)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = glam::Vec3::splat(2.0);
    let billboard = world.create_instance(ClassId::BillboardGui).unwrap();
    if let Some(node) = world.node_mut(billboard)
        && let InstanceComponent::GuiLayer(layer) = &mut node.component
    {
        layer.adornee = Some(part);
        layer.size = [
            UDimValue {
                scale: 0.0,
                offset: 100,
            },
            UDimValue {
                scale: 0.0,
                offset: 40,
            },
        ];
    }
    world
        .instances_mut()
        .set_parent(billboard, Some(part))
        .unwrap();
    let label = world.create_instance(ClassId::TextLabel).unwrap();
    if let Some(node) = world.node_mut(label)
        && let InstanceComponent::GuiObject(gui) = &mut node.component
    {
        gui.size = [
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
        ];
        gui.background_transparency = 1.0;
        gui.border_size_pixel = 0;
        gui.text.as_mut().unwrap().text = "Projected".to_owned();
    }
    world
        .instances_mut()
        .set_parent(label, Some(billboard))
        .unwrap();

    let view_proj =
        glam::camera::rh::proj::directx::perspective(70_f32.to_radians(), 1.0, 0.1, 100.0);
    let data = GuiRenderData::from_arena_with_world_layers(
        world.instances(),
        (400, 400),
        (0.0, 0.0, 0.0, 0.0),
        GuiInteraction {
            caret_visible: true,
            ..GuiInteraction::default()
        },
        view_proj,
        &WorldLayerCamera::unobstructed(glam::Vec3::ZERO),
    );
    assert_eq!(data.text_runs.len(), 1);
    assert_eq!(data.text_runs[0].rect, [150.0, 180.0, 100.0, 40.0]);
}

#[test]
fn surface_gui_renders_on_face() {
    let build = |rotation: glam::Quat, face: u8, active: bool| {
        let mut world = World::new();
        let part = world.spawn(asterune_runtime::world_api::Object::block());
        let world_root = world.world_root_id();
        world
            .try_set_instance_parent(part, Some(world_root))
            .unwrap();
        {
            let pose = asterune_runtime::instance::object::Pose::new(
                glam::Vec3::new(0.0, 0.0, -4.0),
                rotation,
            );
            world.instances_mut().set_world_frame(part, pose);
        }
        world
            .object_mut(part)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = glam::Vec3::new(4.0, 2.0, 1.0);
        let surface = world.create_instance(ClassId::SurfaceGui).unwrap();
        if let Some(node) = world.node_mut(surface)
            && let InstanceComponent::GuiLayer(layer) = &mut node.component
        {
            layer.adornee = Some(part);
            layer.face = face;
            layer.active = active;
        }
        world
            .instances_mut()
            .set_parent(surface, Some(part))
            .unwrap();
        let frame = world.create_instance(ClassId::Frame).unwrap();
        if let Some(node) = world.node_mut(frame)
            && let InstanceComponent::GuiObject(gui) = &mut node.component
        {
            gui.size = [
                UDimValue {
                    scale: 1.0,
                    offset: 0,
                },
                UDimValue {
                    scale: 1.0,
                    offset: 0,
                },
            ];
        }
        world
            .instances_mut()
            .set_parent(frame, Some(surface))
            .unwrap();
        (world, frame)
    };
    let view_proj =
        glam::camera::rh::proj::directx::perspective(90_f32.to_radians(), 1.0, 0.1, 100.0);
    let camera = WorldLayerCamera::unobstructed(glam::Vec3::ZERO);
    let layouts = |world: &World| {
        collect_world_layer_layouts(world.instances(), (400, 400), view_proj, &camera)
    };

    let (world, frame) = build(glam::Quat::IDENTITY, 2, true);
    let front = layouts(&world);
    let rect = front
        .interactive
        .iter()
        .find(|rect| rect.instance_id == frame)
        .expect("where the pointer finds it");
    assert!(
        front.drawn.is_empty(),
        "a SurfaceGui is drawn on its part (collect_world_surfaces), not over the view"
    );
    let expected_w = 4.0 / 3.5 * 200.0;
    let expected_h = 2.0 / 3.5 * 200.0;
    assert!(
        (rect.w - expected_w).abs() < 1.0,
        "{} vs {expected_w}",
        rect.w
    );
    assert!(
        (rect.h - expected_h).abs() < 1.0,
        "{} vs {expected_h}",
        rect.h
    );
    assert!((rect.x + rect.w * 0.5 - 200.0).abs() < 1.0);
    assert!((rect.y + rect.h * 0.5 - 200.0).abs() < 1.0);

    let (world, _) = build(glam::Quat::IDENTITY, 2, false);
    assert!(
        layouts(&world).interactive.is_empty(),
        "an inactive one does not"
    );

    let (world, _) = build(glam::Quat::IDENTITY, 5, true);
    assert!(
        layouts(&world).interactive.is_empty(),
        "a face turned away is not seen"
    );

    let (world, frame) = build(
        glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        0,
        true,
    );
    let right = layouts(&world);
    let rect = right
        .interactive
        .iter()
        .find(|rect| rect.instance_id == frame)
        .expect("the right face faces us");
    let distance = 4.0 - 2.0;
    assert!((rect.w - 1.0 / distance * 200.0).abs() < 1.0, "{}", rect.w);
    assert!((rect.h - 2.0 / distance * 200.0).abs() < 1.0, "{}", rect.h);
    let (world, _) = build(
        glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        5,
        true,
    );
    assert!(
        layouts(&world).interactive.is_empty(),
        "and the Front face now looks sideways, edge-on or away"
    );
}

#[test]
fn surface_gui_layout_uses_face_canvas() {
    let mut world = World::new();
    let part = world.spawn(asterune_runtime::world_api::Object::block());
    let world_root = world.world_root_id();
    world
        .try_set_instance_parent(part, Some(world_root))
        .unwrap();
    {
        let pose = asterune_runtime::instance::object::Pose::new(
            glam::Vec3::new(0.0, 0.0, -4.0),
            world.world_pose(part).unwrap().rotation,
        );
        world.instances_mut().set_world_frame(part, pose);
    }
    world
        .object_mut(part)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = glam::Vec3::new(4.0, 2.0, 1.0);
    let surface = world.create_instance(ClassId::SurfaceGui).unwrap();
    if let Some(node) = world.node_mut(surface)
        && let InstanceComponent::GuiLayer(layer) = &mut node.component
    {
        layer.face = 2;
        layer.canvas_size = [400.0, 200.0];
    }
    world
        .instances_mut()
        .set_parent(surface, Some(part))
        .unwrap();
    let frame = world.create_instance(ClassId::Frame).unwrap();
    if let Some(node) = world.node_mut(frame)
        && let InstanceComponent::GuiObject(gui) = &mut node.component
    {
        gui.size = [
            UDimValue {
                scale: 0.5,
                offset: 0,
            },
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
        ];
    }
    world
        .instances_mut()
        .set_parent(frame, Some(surface))
        .unwrap();

    let found = collect_world_surfaces(world.instances(), glam::Vec3::ZERO, 8);
    assert_eq!(found.len(), 1, "the back face (+Z) looks at the camera");
    let surface = &found[0];
    assert_eq!(surface.canvas, (400.0, 200.0));
    assert!((surface.center - glam::Vec3::new(0.0, 0.0, -3.5)).length() < 1e-4);
    assert!((surface.normal - glam::Vec3::Z).length() < 1e-4);
    assert!((surface.half_across.length() - 2.0).abs() < 1e-4);
    assert!((surface.half_down.length() - 1.0).abs() < 1e-4);
    let rect = surface
        .layouts
        .iter()
        .find(|rect| rect.instance_id == frame)
        .expect("the frame is laid out on the canvas");
    assert!(
        (rect.w - 200.0).abs() < 0.5 && (rect.h - 200.0).abs() < 0.5,
        "{} x {}",
        rect.w,
        rect.h
    );
    assert!(
        collect_world_surfaces(world.instances(), glam::Vec3::new(0.0, 0.0, -10.0), 8).is_empty(),
        "seen from behind it is not drawn"
    );
}

#[test]
fn surface_gui_faces_point_outward() {
    for face in 0..6u8 {
        let mut world = World::new();
        let part = world.spawn(asterune_runtime::world_api::Object::block());
        let world_root = world.world_root_id();
        world
            .try_set_instance_parent(part, Some(world_root))
            .unwrap();
        world
            .object_mut(part)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = glam::Vec3::new(4.0, 2.0, 3.0);
        let surface = world.create_instance(ClassId::SurfaceGui).unwrap();
        if let Some(node) = world.node_mut(surface)
            && let InstanceComponent::GuiLayer(layer) = &mut node.component
        {
            layer.face = face;
        }
        world
            .instances_mut()
            .set_parent(surface, Some(part))
            .unwrap();
        let label = world.create_instance(ClassId::Frame).unwrap();
        world
            .instances_mut()
            .set_parent(label, Some(surface))
            .unwrap();
        let normal = match face {
            0 => glam::Vec3::X,
            1 => glam::Vec3::Y,
            2 => glam::Vec3::Z,
            3 => glam::Vec3::NEG_X,
            4 => glam::Vec3::NEG_Y,
            _ => glam::Vec3::NEG_Z,
        };
        let found = collect_world_surfaces(world.instances(), normal * 20.0, 8);
        assert_eq!(found.len(), 1, "face {face} is seen from outside");
        let surface = &found[0];
        assert!((surface.normal - normal).length() < 1e-4, "face {face}");
        let out = surface.half_across.cross(surface.half_down).normalize();
        assert!(
            (out + normal).length() < 1e-4,
            "face {face}: across then down turns clockwise seen from outside"
        );
    }
}

#[test]
fn unclipped_quads_form_one_batch() {
    let data = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: (0..1_000)
            .map(|index| GuiQuad::new([index as f32, 0.0, 1.0, 1.0], [1.0; 4]))
            .collect(),
        gradients: Vec::new(),
        text_runs: Vec::new().into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    let prepared = prepare_instances(&data.quads, &data.gradients, (1280, 720), &[]);
    let (instances, batches) = (prepared.instances, prepared.batches);
    assert_eq!(instances.len(), 1_000);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].instance_count, 1_000);

    let mut timings = Vec::with_capacity(101);
    for _ in 0..101 {
        let start = std::time::Instant::now();
        let _ = prepare_instances(&data.quads, &data.gradients, (1280, 720), &[]);
        timings.push(start.elapsed());
    }
    timings.sort_unstable();
    eprintln!("median 1,000-quad preparation: {:?}", timings[50]);
    assert!(
        timings[50] < std::time::Duration::from_millis(1),
        "median 1,000-quad preparation took {:?}",
        timings[50]
    );
}

#[test]
fn unresolved_image_skips_draw() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut image = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    image.size = [
        UDimValue {
            scale: 0.0,
            offset: 64,
        },
        UDimValue {
            scale: 0.0,
            offset: 64,
        },
    ];
    image.background_transparency = 1.0;
    image.border_size_pixel = 0;
    let props = image.image.as_mut().unwrap();
    props.image = "example://187748738".to_owned();
    let image_id = arena.allocate(
        ClassId::ImageLabel,
        "Foreign",
        InstanceComponent::GuiObject(image),
    );
    arena.set_parent(image_id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert!(
        data.quads.is_empty(),
        "an image with no texture behind it must emit no quad, got {:?}",
        data.quads
    );
}

fn painted_frame(
    configure: impl FnOnce(&mut asterune_runtime::gui::GuiLayoutComponent),
    kind: asterune_runtime::gui::GuiLayoutKind,
) -> GuiRenderData {
    use asterune_runtime::gui::GuiLayoutComponent;
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
    frame.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
    ];
    frame.corner_radius = 12.0;
    frame.border_size_pixel = 2;
    let frame_id = arena.allocate(ClassId::Frame, "Card", InstanceComponent::GuiObject(frame));
    arena.set_parent(frame_id, Some(screen)).unwrap();

    let mut layout = GuiLayoutComponent::new(kind);
    configure(&mut layout);
    arena.add_gui_component(frame_id, layout).unwrap();

    GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0))
}

fn bordered_frame(border_mode: u8, transparency: f32) -> GuiRenderData {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let px = |offset| UDimValue { scale: 0.0, offset };
    let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
    frame.position = [px(20), px(20)];
    frame.size = [px(40), px(20)];
    frame.background_color = [1.0; 3];
    frame.background_transparency = transparency;
    frame.border_color = [1.0, 0.0, 0.0];
    frame.border_size_pixel = 6;
    frame.border_mode = border_mode;
    let frame = arena.allocate(ClassId::Frame, "Card", InstanceComponent::GuiObject(frame));
    arena.set_parent(frame, Some(screen)).unwrap();
    GuiRenderData::from_arena(&arena, (128, 60), (0.0, 0.0, 0.0, 0.0))
}

#[test]
fn square_borders_have_square_corners() {
    use crate::render::gui::expand::render_gui_to_rgba;
    for (border_mode, outward) in [(0, 6), (1, 3), (2, 0)] {
        for transparency in [0.0, 0.5] {
            let data = bordered_frame(border_mode, transparency);
            let picture =
                render_gui_to_rgba(&data, (128, 60), [0.0, 0.0, 0.0, 1.0]).expect("GPU adapter");
            for (x, y) in (0..128).flat_map(|x| (0..60).map(move |y| (x, y))) {
                let inside =
                    |by: i32| (20 - by..60 + by).contains(&x) && (20 - by..40 + by).contains(&y);
                let red = inside(outward) && !inside(outward - 6);
                let shown = &picture[((y * 128 + x) * 4) as usize..][..3];
                let place = (border_mode, transparency, x, y);
                assert_eq!(shown[0] > 0, inside(outward), "{place:?}: {shown:?}");
                let white = inside(0) && (!red || transparency > 0.0);
                assert_eq!(shown[1] > 0, white, "{place:?}: {shown:?}");
            }
        }
    }
}

#[test]
fn gradient_paints_parent_fill() {
    use asterune_runtime::gui::{ColorStop, GuiLayoutKind};
    let data = painted_frame(
        |layout| {
            layout.gradient_stops = vec![
                ColorStop::new(0.0, [1.0, 0.0, 0.0]),
                ColorStop {
                    at: 1.0,
                    color: [0.0, 0.0, 1.0],
                    opacity: 0.5,
                },
            ];
            layout.gradient_angle = 90.0;
        },
        GuiLayoutKind::Gradient,
    );
    assert_eq!(data.gradients.len(), 1, "one gradient, one ramp");
    assert_eq!(data.gradients[0].stops.len(), 2);
    assert_eq!(data.gradients[0].stops[1].opacity, 0.5);
    let fill = data
        .quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Shape { .. }))
        .expect("the frame draws a shape");
    assert_eq!(
        fill.fill_gradient,
        Some(0),
        "the fill references the ramp by index rather than carrying its stops"
    );
}

#[test]
fn shadow_drawn_before_fill() {
    use asterune_runtime::gui::GuiLayoutKind;
    let data = painted_frame(
        |layout| {
            layout.shadow.blur = 24.0;
            layout.shadow.spread = 2.0;
            layout.shadow.offset = [0.0, 6.0];
            layout.shadow.opacity = 0.4;
        },
        GuiLayoutKind::Shadow,
    );
    assert!(
        matches!(
            data.quads[0].surface,
            GuiSurface::Shadow {
                blur: 24.0,
                spread: 2.0,
                offset: [0.0, 6.0],
                inner: false
            }
        ),
        "the shadow draws first, so the fill lands on top of it: {:?}",
        data.quads[0].surface
    );
    assert_eq!(data.quads[0].color[3], 0.4);
    assert_eq!(
        data.quads[0].corner_radii, [12.0; 4],
        "a shadow traces the silhouette it is cast by, corners included"
    );
    assert!(
        matches!(data.quads[1].surface, GuiSurface::Shape { .. }),
        "the fill follows the shadow"
    );
}

#[test]
fn stroke_alignment_offsets_outline() {
    use asterune_runtime::gui::{GuiLayoutKind, StrokeAlign};
    for (align, expected) in [
        (StrokeAlign::Inside, -1.5),
        (StrokeAlign::Center, 0.0),
        (StrokeAlign::Outside, 1.5),
    ] {
        let data = painted_frame(
            |layout| {
                layout.stroke_align = align;
                layout.stroke_thickness = 3.0;
            },
            GuiLayoutKind::Stroke,
        );
        let GuiSurface::Shape { stroke } = data
            .quads
            .iter()
            .find(|quad| matches!(quad.surface, GuiSurface::Shape { .. }))
            .expect("the frame draws a shape")
            .surface
        else {
            unreachable!("filtered to shapes")
        };
        assert_eq!(stroke.thickness, 3.0);
        assert_eq!(
            stroke.center, expected,
            "{align:?} puts the centreline {expected}px from the edge"
        );
    }
}

#[test]
fn identical_gradients_share_ramp() {
    let mut data = GuiRenderData::default();
    let gradient = GuiGradient {
        kind: GuiGradientKind::Linear {
            direction: [0.0, 1.0],
        },
        stops: vec![GuiGradientStop {
            at: 0.0,
            color: [1.0; 3],
            opacity: 1.0,
        }],
    };
    assert_eq!(data.intern_gradient(gradient.clone()), Some(0));
    assert_eq!(data.intern_gradient(gradient), Some(0));
    assert_eq!(data.gradients.len(), 1);
}

#[test]
fn gradient_ramp_interpolates_stops() {
    let ramp = bake(&GuiGradient {
        kind: GuiGradientKind::Linear {
            direction: [1.0, 0.0],
        },
        stops: vec![
            GuiGradientStop {
                at: 0.0,
                color: [1.0, 0.0, 0.0],
                opacity: 1.0,
            },
            GuiGradientStop {
                at: 1.0,
                color: [0.0, 0.0, 1.0],
                opacity: 1.0,
            },
        ],
    });
    assert_eq!(ramp.len(), RAMP_WIDTH as usize);
    let red = half_to_f32(ramp[0]);
    let blue = half_to_f32(ramp[RAMP_WIDTH as usize - 1]);
    let middle = half_to_f32(ramp[RAMP_WIDTH as usize / 2]);
    assert!(
        red[0] > 0.99 && red[2] < 0.01,
        "first sample is the first stop"
    );
    assert!(
        blue[2] > 0.99 && blue[0] < 0.01,
        "last sample is the last stop"
    );
    assert!(
        (middle[0] - 0.5).abs() < 0.02 && (middle[2] - 0.5).abs() < 0.02,
        "the midpoint is halfway between them, got {middle:?}"
    );
}

fn half_to_f32(sample: [u16; 4]) -> [f32; 4] {
    sample.map(|bits| {
        let sign = f32::from_bits(u32::from(bits & 0x8000) << 16);
        let exponent = i32::from((bits >> 10) & 0x1f);
        let mantissa = f32::from(bits & 0x03ff);
        let value = if exponent == 0 {
            mantissa * 2.0f32.powi(-24)
        } else {
            (1.0 + mantissa / 1024.0) * 2.0f32.powi(exponent - 15)
        };
        if sign.is_sign_negative() {
            -value
        } else {
            value
        }
    })
}

struct PaintScene {
    arena: InstanceArena,
    screen: InstanceId,
}

impl PaintScene {
    fn new() -> Self {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        Self { arena, screen }
    }

    fn surface(
        &mut self,
        name: &str,
        parent: Option<InstanceId>,
        rect: [f32; 4],
        color: [f32; 3],
        opacity: f32,
        radius: f32,
    ) -> InstanceId {
        let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
        frame.position = [
            UDimValue {
                scale: 0.0,
                offset: rect[0] as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: rect[1] as i32,
            },
        ];
        frame.size = [
            UDimValue {
                scale: 0.0,
                offset: rect[2] as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: rect[3] as i32,
            },
        ];
        frame.background_color = color;
        frame.background_transparency = 1.0 - opacity;
        frame.border_size_pixel = 0;
        frame.corner_radius = radius;
        let id = self
            .arena
            .allocate(ClassId::Frame, name, InstanceComponent::GuiObject(frame));
        self.arena
            .set_parent(id, Some(parent.unwrap_or(self.screen)))
            .unwrap();
        id
    }

    fn label(
        &mut self,
        name: &str,
        parent: InstanceId,
        rect: [f32; 4],
        text: &str,
        size: f32,
        weight: u32,
        color: [f32; 3],
    ) -> InstanceId {
        let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
        label.position = [
            UDimValue {
                scale: 0.0,
                offset: rect[0] as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: rect[1] as i32,
            },
        ];
        label.size = [
            UDimValue {
                scale: 0.0,
                offset: rect[2] as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: rect[3] as i32,
            },
        ];
        label.background_transparency = 1.0;
        label.border_size_pixel = 0;
        let properties = label.text.as_mut().unwrap();
        properties.text = text.to_owned();
        properties.text_size = size;
        properties.font_weight = weight;
        properties.text_color = color;
        properties.text_x_alignment = TextXAlignment::Left;
        let id = self.arena.allocate(
            ClassId::TextLabel,
            name,
            InstanceComponent::GuiObject(label),
        );
        self.arena.set_parent(id, Some(parent)).unwrap();
        id
    }

    fn decorate(
        &mut self,
        parent: InstanceId,
        kind: asterune_runtime::gui::GuiLayoutKind,
        configure: impl FnOnce(&mut asterune_runtime::gui::GuiLayoutComponent),
    ) {
        let mut layout = asterune_runtime::gui::GuiLayoutComponent::new(kind);
        configure(&mut layout);
        self.arena.add_gui_component(parent, layout).unwrap();
    }
}

fn hex(value: u32) -> [f32; 3] {
    [
        ((value >> 16) & 0xff) as f32 / 255.0,
        ((value >> 8) & 0xff) as f32 / 255.0,
        (value & 0xff) as f32 / 255.0,
    ]
}

#[test]
#[ignore]
fn capture_world_scripts() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the script capture");
        return;
    };
    let viewport = (1088u32, 760u32);
    let page = hex(0x1B1B1F);
    let mut scene = PaintScene::new();
    let panel = scene.surface("Panel", None, [0.0, 0.0, 1088.0, 760.0], page, 1.0, 0.0);
    let rows = [
        ("English", "Save the place before you publish it"),
        ("العربية", "احفظ المكان قبل أن تنشره"),
        ("فارسی", "مکان را پیش از انتشار ذخیره کنید ۱۲۳"),
        ("اردو", "شائع کرنے سے پہلے جگہ محفوظ کریں"),
        ("עברית", "שמור את המקום לפני שתפרסם אותו"),
        ("日本語", "公開する前に場所を保存してください。"),
        ("한국어", "게시하기 전에 장소를 저장하세요."),
        ("简体中文", "发布前请保存场景。"),
        ("繁體中文", "發佈前請儲存場景。"),
        ("Vocalized", "مَرْحَبًا بِكُمْ فِي الْمَكَانِ الْجَدِيدِ"),
        ("Mixed", "Part «חלק 3» has 2 children — 部品 مرحبا"),
    ];
    for (index, (name, text)) in rows.iter().enumerate() {
        let y = 16.0 + index as f32 * 52.0;
        scene.label(
            name,
            panel,
            [16.0, y, 110.0, 24.0],
            name,
            14.0,
            600,
            hex(0x9A9AA2),
        );
        for (column, weight) in [300u32, 400, 600].into_iter().enumerate() {
            scene.label(
                name,
                panel,
                [130.0 + column as f32 * 320.0, y, 310.0, 24.0],
                text,
                if column == 1 { 17.0 } else { 15.0 },
                weight,
                hex(0xF2F2F4),
            );
        }
    }
    let wrapped = scene.label(
        "Wrapped",
        panel,
        [16.0, 600.0, 300.0, 150.0],
        "長い文章は空白がなくても、句読点の前で行を折り返さずに、ちゃんと次の行へ送られます。",
        16.0,
        400,
        hex(0xF2F2F4),
    );
    let wrapped_arabic = scene.label(
        "WrappedArabic",
        panel,
        [340.0, 600.0, 300.0, 150.0],
        "النص العربي الطويل يلتف عند المسافات ويبقى متصلاً، والأرقام 2026 تبقى من اليسار إلى اليمين.",
        16.0,
        400,
        hex(0xF2F2F4),
    );
    for id in [wrapped, wrapped_arabic] {
        if let Some(node) = scene.arena.get_mut(id)
            && let InstanceComponent::GuiObject(object) = &mut node.component
            && let Some(text) = object.text.as_mut()
        {
            text.text_wrapped = true;
            text.text_y_alignment = TextYAlignment::Top;
        }
    }
    let data = GuiRenderData::from_arena(&scene.arena, viewport, (0.0, 0.0, 0.0, 0.0));
    let Some(pixels) =
        super::super::super::render_gui_to_rgba(&data, viewport, [page[0], page[1], page[2], 1.0])
    else {
        eprintln!("no GPU adapter; skipping capture");
        return;
    };
    let image = image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba");
    let path = std::path::PathBuf::from(dir).join("world-scripts.png");
    image.save(&path).expect("save png");
    eprintln!("wrote {}", path.display());
}

#[test]
#[ignore]
fn capture_paint_showcase() {
    use asterune_runtime::gui::{ColorStop, GradientStyle, GuiLayoutKind, StrokeAlign};

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write paint captures");
        return;
    };
    let viewport = (1920u32, 1080u32);
    let page = hex(0x050506);
    let surface = hex(0x3E3E3E);
    let mut scene = PaintScene::new();

    let tile = scene.surface(
        "LogoTile",
        None,
        [18.0, 18.0, 32.0, 32.0],
        hex(0x17112F),
        1.0,
        5.0,
    );
    for (name, rect, color, rotation) in [
        ("FaceTop", [26.0, 25.0, 17.0, 10.0], hex(0x7B72E8), 0.0),
        ("FaceLeft", [26.0, 33.0, 8.0, 9.0], hex(0x5B4FD6), 0.0),
        ("FaceRight", [34.0, 33.0, 8.0, 9.0], hex(0x3D3399), 0.0),
    ] {
        let face = scene.surface(name, Some(tile), rect, color, 1.0, 1.0);
        let _ = rotation;
        let _ = face;
    }

    for (name, x) in [("ChatToggle", 61.0), ("PlayersToggle", 103.0)] {
        let button = scene.surface(name, None, [x, 19.0, 30.0, 30.0], surface, 0.5, 4.0);
        scene.decorate(button, GuiLayoutKind::Stroke, |stroke| {
            stroke.stroke_thickness = 1.0;
            stroke.stroke_color = surface;
            stroke.stroke_transparency = 0.5;
            stroke.stroke_align = StrokeAlign::Outside;
        });
    }
    scene.surface(
        "ActiveEdge",
        None,
        [60.0, 25.0, 3.0, 18.0],
        hex(0x31B5FF),
        1.0,
        1.5,
    );

    let pill = scene.surface(
        "FpsPill",
        None,
        [160.0, 19.0, 76.0, 30.0],
        surface,
        0.5,
        15.0,
    );
    scene.label(
        "Caption",
        pill,
        [14.0, 0.0, 30.0, 30.0],
        "FPS:",
        13.0,
        400,
        hex(0xC7C7C8),
    );
    scene.label(
        "Value",
        pill,
        [44.0, 0.0, 34.0, 30.0],
        "280",
        13.0,
        700,
        hex(0xFFFFFF),
    );

    let panel = scene.surface(
        "ChatPanel",
        None,
        [19.0, 68.0, 466.0, 253.0],
        surface,
        0.5,
        4.0,
    );
    scene.decorate(panel, GuiLayoutKind::Shadow, |shadow| {
        shadow.shadow.blur = 18.0;
        shadow.shadow.spread = -4.0;
        shadow.shadow.offset = [0.0, 5.0];
        shadow.shadow.opacity = 0.42;
    });
    scene.decorate(panel, GuiLayoutKind::Stroke, |stroke| {
        stroke.stroke_thickness = 1.0;
        stroke.stroke_color = surface;
        stroke.stroke_transparency = 0.5;
        stroke.stroke_align = StrokeAlign::Outside;
    });
    scene.label(
        "Notice",
        panel,
        [14.0, 12.0, 430.0, 20.0],
        "Chat translation enabled. Other languages will be translated into",
        14.0,
        400,
        hex(0x909091),
    );
    scene.label(
        "Notice2",
        panel,
        [14.0, 31.0, 430.0, 20.0],
        "English - UK.",
        14.0,
        400,
        hex(0x909091),
    );

    let well = scene.surface(
        "Input",
        Some(panel),
        [14.0, 209.0, 398.0, 31.0],
        [0.0; 3],
        0.43,
        3.5,
    );
    scene.decorate(well, GuiLayoutKind::Stroke, |stroke| {
        stroke.stroke_thickness = 1.0;
        stroke.stroke_color = [1.0; 3];
        stroke.stroke_transparency = 0.0;
        stroke.stroke_align = StrokeAlign::Center;
    });
    scene.decorate(well, GuiLayoutKind::Gradient, |gradient| {
        gradient.gradient_target = PaintTarget::Stroke;
        gradient.gradient_angle = 90.0;
        gradient.gradient_stops = vec![
            ColorStop {
                at: 0.0,
                color: [0.0; 3],
                opacity: 0.08,
            },
            ColorStop {
                at: 0.96,
                color: [0.0; 3],
                opacity: 0.08,
            },
            ColorStop {
                at: 1.0,
                color: hex(0x707070),
                opacity: 0.54,
            },
        ];
    });
    scene.label(
        "Placeholder",
        well,
        [11.0, 0.0, 380.0, 31.0],
        "Press / to start chatting or click here",
        14.0,
        400,
        hex(0xCCCCCC),
    );

    let send = scene.surface(
        "Send",
        Some(panel),
        [423.0, 209.0, 30.0, 30.0],
        hex(0x005FB8),
        1.0,
        3.5,
    );
    scene.decorate(send, GuiLayoutKind::Stroke, |stroke| {
        stroke.stroke_thickness = 1.0;
        stroke.stroke_color = [1.0; 3];
        stroke.stroke_transparency = 0.0;
        stroke.stroke_align = StrokeAlign::Center;
    });
    scene.decorate(send, GuiLayoutKind::Gradient, |gradient| {
        gradient.gradient_target = PaintTarget::Stroke;
        gradient.gradient_angle = 90.0;
        gradient.gradient_stops = vec![
            ColorStop {
                at: 0.0,
                color: [1.0; 3],
                opacity: 0.08,
            },
            ColorStop {
                at: 0.9,
                color: [1.0; 3],
                opacity: 0.08,
            },
            ColorStop {
                at: 1.0,
                color: [0.0; 3],
                opacity: 0.4,
            },
        ];
    });
    let mut glyph = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    glyph.position = [
        UDimValue {
            scale: 0.0,
            offset: 7,
        },
        UDimValue {
            scale: 0.0,
            offset: 7,
        },
    ];
    glyph.size = [
        UDimValue {
            scale: 0.0,
            offset: 16,
        },
        UDimValue {
            scale: 0.0,
            offset: 16,
        },
    ];
    glyph.background_transparency = 1.0;
    glyph.border_size_pixel = 0;
    glyph.image.as_mut().unwrap().image = "asterune://icon/send".to_owned();
    glyph.image.as_mut().unwrap().image_color = [1.0; 3];
    let glyph_id = scene.arena.allocate(
        ClassId::ImageLabel,
        "SendGlyph",
        InstanceComponent::GuiObject(glyph),
    );
    scene.arena.set_parent(glyph_id, Some(send)).unwrap();

    let showcase = scene.surface(
        "Showcase",
        None,
        [19.0, 360.0, 466.0, 190.0],
        surface,
        0.5,
        8.0,
    );
    scene.decorate(showcase, GuiLayoutKind::Shadow, |shadow| {
        shadow.shadow.blur = 44.0;
        shadow.shadow.spread = -10.0;
        shadow.shadow.offset = [0.0, 16.0];
        shadow.shadow.opacity = 0.55;
    });
    let swatches: [(&str, GradientStyle, Vec<ColorStop>); 3] = [
        (
            "Linear",
            GradientStyle::Linear,
            vec![
                ColorStop::new(0.0, hex(0x7B72E8)),
                ColorStop::new(1.0, hex(0x3D3399)),
            ],
        ),
        (
            "Radial",
            GradientStyle::Radial,
            vec![
                ColorStop::new(0.0, hex(0x31B5FF)),
                ColorStop {
                    at: 1.0,
                    color: hex(0x005FB8),
                    opacity: 0.2,
                },
            ],
        ),
        (
            "Angular",
            GradientStyle::Angular,
            vec![
                ColorStop::new(0.0, hex(0x7B72E8)),
                ColorStop::new(0.34, hex(0x31B5FF)),
                ColorStop::new(0.67, hex(0xFA5252)),
                ColorStop::new(1.0, hex(0x7B72E8)),
            ],
        ),
    ];
    for (index, (name, style, stops)) in swatches.into_iter().enumerate() {
        let x = 16.0 + index as f32 * 150.0;
        let swatch = scene.surface(
            name,
            Some(showcase),
            [x, 16.0, 134.0, 110.0],
            [1.0; 3],
            1.0,
            12.0,
        );
        scene.decorate(swatch, GuiLayoutKind::Gradient, move |gradient| {
            gradient.gradient_style = style;
            gradient.gradient_angle = 125.0;
            gradient.gradient_stops = stops;
            gradient.gradient_circular = true;
            gradient.gradient_radius = 0.7;
        });
        scene.label(
            name,
            showcase,
            [x, 136.0, 134.0, 20.0],
            name,
            13.0,
            500,
            hex(0xC7C7C8),
        );
    }
    let well2 = scene.surface(
        "Inset",
        Some(showcase),
        [16.0, 158.0, 434.0, 18.0],
        [0.0; 3],
        0.5,
        9.0,
    );
    scene.decorate(well2, GuiLayoutKind::Shadow, |shadow| {
        shadow.shadow.blur = 6.0;
        shadow.shadow.spread = 1.0;
        shadow.shadow.offset = [0.0, 2.0];
        shadow.shadow.opacity = 0.8;
        shadow.shadow.inset = true;
    });

    let card = scene.surface(
        "ClipCard",
        None,
        [19.0, 570.0, 220.0, 120.0],
        surface,
        0.5,
        20.0,
    );
    if let Some(node) = scene.arena.get_mut(card)
        && let InstanceComponent::GuiObject(gui) = &mut node.component
    {
        gui.clips_descendants = true;
    }
    let bleed = scene.surface(
        "Bleed",
        Some(card),
        [0.0, 0.0, 220.0, 120.0],
        [1.0; 3],
        1.0,
        0.0,
    );
    scene.decorate(bleed, GuiLayoutKind::Gradient, |gradient| {
        gradient.gradient_angle = 125.0;
        gradient.gradient_stops = vec![
            ColorStop::new(0.0, hex(0x31B5FF)),
            ColorStop::new(1.0, hex(0x7B72E8)),
        ];
    });
    scene.label(
        "Clipped",
        bleed,
        [16.0, 44.0, 200.0, 24.0],
        "cut to the corners",
        15.0,
        600,
        hex(0x0A0A18),
    );

    let data = GuiRenderData::from_arena(&scene.arena, viewport, (0.0, 0.0, 0.0, 0.0));
    eprintln!(
        "paint showcase: {} quads, {} ramps",
        data.quads.len(),
        data.gradients.len()
    );
    let Some(pixels) =
        super::super::super::render_gui_to_rgba(&data, viewport, [page[0], page[1], page[2], 1.0])
    else {
        eprintln!("no GPU adapter; skipping capture");
        return;
    };
    let image = image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba");
    let path = std::path::PathBuf::from(dir).join("paint-showcase.png");
    image.save(&path).expect("save png");
    eprintln!("wrote {}", path.display());
}

#[test]
fn overflowing_text_ellipsis() {
    fn run(truncate: u8, width: i32) -> String {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();

        let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
        label.size = [
            UDimValue {
                scale: 0.0,
                offset: width,
            },
            UDimValue {
                scale: 0.0,
                offset: 20,
            },
        ];
        label.background_transparency = 1.0;
        label.border_size_pixel = 0;
        let text = label.text.as_mut().unwrap();
        text.text = "Rocket Launcher".to_owned();
        text.text_size = 14.0;
        text.text_truncate = truncate;
        let id = arena.allocate(
            ClassId::TextLabel,
            "Slot",
            InstanceComponent::GuiObject(label),
        );
        arena.set_parent(id, Some(screen)).unwrap();

        let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
        data.text_runs
            .first()
            .map(|run| run.text.clone())
            .unwrap_or_default()
    }

    assert_eq!(
        run(0, 60),
        "Rocket Launcher",
        "without TextTruncate the run is untouched, and clips as it always did"
    );
    assert_eq!(
        run(1, 400),
        "Rocket Launcher",
        "text that fits is never rewritten"
    );
    assert_eq!(
        run(1, 80),
        "Rocket\u{2026}",
        "AtEnd backs up to the word boundary"
    );
    assert_eq!(run(2, 80), "Rocket La\u{2026}", "SplitWord keeps what fits");
    assert_eq!(run(1, 50), "Rocke\u{2026}");
    assert_eq!(run(2, 50), "Rocke\u{2026}");
}

#[test]
fn per_corner_radii_apply() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
    frame.size = [
        UDimValue {
            scale: 0.0,
            offset: 120,
        },
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
    ];
    frame.border_size_pixel = 0;
    frame.corner_radii = Some([8.0, 8.0, 0.0, 0.0]);
    let id = arena.allocate(ClassId::Frame, "Tab", InstanceComponent::GuiObject(frame));
    arena.set_parent(id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let quad = data.quads.first().expect("the frame draws");
    assert_eq!(quad.corner_radii, [8.0, 8.0, 0.0, 0.0]);
    assert!(
        matches!(quad.surface, GuiSurface::Shape { .. }),
        "one rounded corner is enough to take the painted path, got {:?}",
        quad.surface
    );
}

#[test]
fn text_run_carries_spacing_and_grapheme_limit() {
    fn run(configure: impl FnOnce(&mut TextProperties)) -> GuiTextRun {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
        label.size = [
            UDimValue {
                scale: 0.0,
                offset: 200,
            },
            UDimValue {
                scale: 0.0,
                offset: 60,
            },
        ];
        label.background_transparency = 1.0;
        label.border_size_pixel = 0;
        let text = label.text.as_mut().unwrap();
        text.text = "Tracking".to_owned();
        text.text_size = 16.0;
        configure(text);
        let id = arena.allocate(
            ClassId::TextLabel,
            "Heading",
            InstanceComponent::GuiObject(label),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
        data.text_runs.first().cloned().expect("one run")
    }

    let plain = run(|_| {});
    assert_eq!(plain.style.letter_spacing, 0.0);
    assert_eq!(plain.style.line_height, 1.0);
    assert_eq!(plain.max_visible, None);

    let tracked = run(|text| text.letter_spacing = 2.5);
    assert_eq!(tracked.style.letter_spacing, 2.5);
    let loose = run(|text| text.line_height = 1.8);
    assert_eq!(loose.style.line_height, 1.8);
    let typed = run(|text| text.max_visible_graphemes = 3);
    assert_eq!(typed.max_visible, Some(3));
    assert_eq!(
        run(|text| text.max_visible_graphemes = -1).max_visible,
        None
    );
}

#[test]
fn caret_position_is_measured() {
    fn caret(text: &str, alignment: TextXAlignment) -> [f32; 4] {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut box_ = GuiObjectComponent::new(GuiObjectKind::TextBox);
        box_.size = [
            UDimValue {
                scale: 0.0,
                offset: 200,
            },
            UDimValue {
                scale: 0.0,
                offset: 30,
            },
        ];
        box_.background_transparency = 1.0;
        box_.border_size_pixel = 0;
        let properties = box_.text.as_mut().unwrap();
        properties.text = text.to_owned();
        properties.text_size = 14.0;
        properties.text_x_alignment = alignment;
        properties.text_y_alignment = TextYAlignment::Center;
        box_.text_box.as_mut().unwrap().cursor_position = text.len();
        let id = arena.allocate(
            ClassId::TextBox,
            "Field",
            InstanceComponent::GuiObject(box_),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        let data = GuiRenderData::from_arena_with_interaction(
            &arena,
            (640, 480),
            (0.0, 0.0, 0.0, 0.0),
            None,
            None,
            Some(id),
        );
        data.quads.last().expect("the caret draws").rect
    }

    let measured =
        text_metrics::line_advance_width("Hello", 14.0, GuiFontFace::from_weight(400, false), 0.0);
    let left = caret("Hello", TextXAlignment::Left);
    assert!(
        (left[0] - measured.round()).abs() <= 1.0,
        "a left-aligned caret sits at the measured end of the text: {} vs {measured}",
        left[0]
    );
    let centred = caret("Hello", TextXAlignment::Center);
    assert!(
        (centred[0] - (100.0 + measured * 0.5).round()).abs() <= 1.0,
        "a centred caret follows the text, got {}",
        centred[0]
    );
    assert!(
        (caret("Hello", TextXAlignment::Right)[0] - 199.0).abs() <= 1.0,
        "and a right-aligned one ends at the edge"
    );
    assert!(caret("WWWWW", TextXAlignment::Left)[0] > left[0]);
    assert!(caret("iiiii", TextXAlignment::Left)[0] < left[0]);
}

#[test]
fn outline_only_stroke() {
    use asterune_runtime::gui::{GuiDecor, StrokeAlign};

    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut ring = GuiObjectComponent::new(GuiObjectKind::Frame);
    ring.size = [
        UDimValue {
            scale: 0.0,
            offset: 20,
        },
        UDimValue {
            scale: 0.0,
            offset: 20,
        },
    ];
    ring.background_transparency = 1.0;
    ring.corner_radius = 10.0;
    ring.border_size_pixel = 2;
    ring.border_color = [1.0, 1.0, 1.0];
    ring.decor = Some(Box::new(GuiDecor {
        fill_gradient: None,
        stroke_gradient: None,
        stroke_align: StrokeAlign::Inside,
        stroke_opacity: 1.0,
        shadows: Vec::new(),
        ..Default::default()
    }));
    let id = arena.allocate(ClassId::Frame, "Ring", InstanceComponent::GuiObject(ring));
    arena.set_parent(id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (200, 200), (0.0, 0.0, 0.0, 0.0));
    let quad = data
        .quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Shape { .. }))
        .expect("the ring should draw");
    assert!(quad.color[3] <= 0.0, "and draw nothing in its middle");
    let GuiSurface::Shape { stroke } = &quad.surface else {
        unreachable!("matched above")
    };
    assert_eq!(stroke.thickness, 2.0);
    assert!(
        stroke.color[3] > 0.99,
        "the outline draws at its own strength, got {:?}",
        stroke.color
    );
}

#[test]
fn empty_text_box_draws_placeholder() {
    fn run(text: &str) -> Option<(String, [f32; 4])> {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut box_ = GuiObjectComponent::new(GuiObjectKind::TextBox);
        box_.size = [
            UDimValue {
                scale: 0.0,
                offset: 200,
            },
            UDimValue {
                scale: 0.0,
                offset: 30,
            },
        ];
        let properties = box_.text.as_mut().unwrap();
        properties.text = text.to_owned();
        properties.text_size = 14.0;
        properties.text_color = [1.0, 1.0, 1.0];
        properties.placeholder = "Say something".to_owned();
        properties.placeholder_color = [0.5, 0.5, 0.5];
        let id = arena.allocate(
            ClassId::TextBox,
            "Field",
            InstanceComponent::GuiObject(box_),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
        data.text_runs
            .first()
            .map(|run| (run.text.clone(), run.color))
    }

    let (empty, ink) = run("").expect("an empty box still draws a run");
    assert_eq!(empty, "Say something");
    assert!(
        (ink[0] - 0.5).abs() < 0.01,
        "the placeholder draws in its own ink, got {ink:?}"
    );

    let (typed, ink) = run("hello").expect("a box with text draws it");
    assert_eq!(typed, "hello");
    assert!((ink[0] - 1.0).abs() < 0.01, "typed text keeps its own ink");
}

#[test]
fn long_placeholder_starts_at_left_and_ends_in_ellipsis() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut box_ = GuiObjectComponent::new(GuiObjectKind::TextBox);
    box_.position = [
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
        UDimValue {
            scale: 0.0,
            offset: 10,
        },
    ];
    box_.size = [
        UDimValue {
            scale: 0.0,
            offset: 90,
        },
        UDimValue {
            scale: 0.0,
            offset: 30,
        },
    ];
    let properties = box_.text.as_mut().unwrap();
    properties.text_size = 14.0;
    properties.placeholder = "Filter by message, rule or script".to_owned();
    let id = arena.allocate(
        ClassId::TextBox,
        "Field",
        InstanceComponent::GuiObject(box_),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let run = data.text_runs.first().expect("the placeholder draws");
    assert_eq!(run.rect[0], 40.0, "the placeholder is not wound back");
    assert!(
        run.text.starts_with("Filter") && run.text.ends_with('\u{2026}'),
        "it keeps its start and ends in an ellipsis: {:?}",
        run.text
    );
}

#[test]
fn long_rich_label_is_cut_to_box_with_ellipsis() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.size = [
        UDimValue {
            scale: 0.0,
            offset: 120,
        },
        UDimValue {
            scale: 0.0,
            offset: 20,
        },
    ];
    let properties = label.text.as_mut().unwrap();
    properties.text_size = 14.0;
    properties.rich_text = true;
    properties.text_truncate = 2;
    properties.text =
        r##"Variable <font face="mono" color="#a0a0ff">unusedCount</font> is never used anywhere"##
            .to_owned();
    let id = arena.allocate(
        ClassId::TextLabel,
        "Message",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let run = data.text_runs.first().expect("the label draws");
    let rich = run.rich.as_ref().expect("it stays rich");
    assert!(
        run.text.starts_with("Variable") && run.text.ends_with('\u{2026}'),
        "it keeps its start and ends in an ellipsis: {:?}",
        run.text
    );
    assert_eq!(rich.text.content, run.text, "the rich run is the cut text");
    let style = asterune_text::TextStyle::new(asterune_text::GuiFontFace::Regular, 14);
    let drawn = asterune_text::layout_rich_text(&rich.text, rich.spec, style, None).bounds[0];
    assert!(drawn <= 120.0, "and fits its box: {drawn}");
}

#[test]
fn text_box_clips_and_scrolls_to_end() {
    fn run(text: &str) -> GuiTextRun {
        let mut arena = InstanceArena::new();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut box_ = GuiObjectComponent::new(GuiObjectKind::TextBox);
        box_.position = [
            UDimValue {
                scale: 0.0,
                offset: 40,
            },
            UDimValue {
                scale: 0.0,
                offset: 10,
            },
        ];
        box_.size = [
            UDimValue {
                scale: 0.0,
                offset: 120,
            },
            UDimValue {
                scale: 0.0,
                offset: 30,
            },
        ];
        let properties = box_.text.as_mut().unwrap();
        properties.text = text.to_owned();
        properties.text_size = 14.0;
        let id = arena.allocate(
            ClassId::TextBox,
            "Field",
            InstanceComponent::GuiObject(box_),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
        data.text_runs
            .first()
            .cloned()
            .expect("the box draws a run")
    }

    let short = run("hi");
    let clip = short.clip_rect.expect("an editable line is clipped");
    assert_eq!([clip.x, clip.y, clip.w, clip.h], [40.0, 10.0, 120.0, 30.0]);
    assert_eq!(short.rect[0], 40.0, "a line that fits is not scrolled");

    let long = run("a sentence far longer than one hundred and twenty pixels");
    assert!(
        long.rect[0] < 40.0,
        "an overflowing line is wound back so its end is in the box, got {}",
        long.rect[0]
    );
    let advance = text_metrics::line_advance_width(
        "a sentence far longer than one hundred and twenty pixels",
        14.0,
        GuiFontFace::from_weight(400, false),
        0.0,
    );
    assert!(
        (long.rect[0] + advance - 160.0).abs() <= 1.0,
        "the end of the line sits at the box's right edge: {} vs 160",
        long.rect[0] + advance
    );
    assert_eq!(long.x_alignment, TextXAlignment::Left);
}

#[test]
fn rotated_child_inherits_scissor() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
    frame.position = [
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
    ];
    frame.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
    ];
    frame.clips_descendants = true;
    let frame_id = arena.allocate(ClassId::Frame, "Frame", InstanceComponent::GuiObject(frame));
    arena.set_parent(frame_id, Some(screen)).unwrap();
    let mut child = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    child.size = [
        UDimValue {
            scale: 0.0,
            offset: 300,
        },
        UDimValue {
            scale: 0.0,
            offset: 30,
        },
    ];
    child.rotation_degrees = 30.0;
    child.text.as_mut().unwrap().text = "turned".to_owned();
    let child_id = arena.allocate(
        ClassId::TextLabel,
        "Child",
        InstanceComponent::GuiObject(child),
    );
    arena.set_parent(child_id, Some(frame_id)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let clip = GuiClipRect {
        x: 100.0,
        y: 100.0,
        w: 200.0,
        h: 100.0,
    };
    let turned: Vec<_> = data
        .quads
        .iter()
        .filter(|quad| quad.rotation_degrees == 30.0)
        .collect();
    assert!(!turned.is_empty(), "the child draws");
    for quad in turned {
        assert_eq!(
            quad.clip_rect,
            Some(clip),
            "every turned quad is cut by the frame"
        );
        assert_eq!(
            quad.clip_mask, None,
            "an upright square frame needs no mask"
        );
    }
    let run = data
        .text_runs
        .iter()
        .find(|run| run.text == "turned")
        .expect("the label's run");
    assert_eq!(run.rotation_degrees, 30.0);
    assert_eq!(run.clip_rect, Some(clip), "and so are its glyphs");
}

#[test]
fn descendants_clipped_to_rounded_corners() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 120,
        },
    ];
    card.border_size_pixel = 0;
    card.corner_radius = 16.0;
    card.clips_descendants = true;
    let card_id = arena.allocate(ClassId::Frame, "Card", InstanceComponent::GuiObject(card));
    arena.set_parent(card_id, Some(screen)).unwrap();

    let mut inner = GuiObjectComponent::new(GuiObjectKind::Frame);
    inner.size = [
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
    ];
    inner.border_size_pixel = 0;
    let inner_id = arena.allocate(ClassId::Frame, "Inner", InstanceComponent::GuiObject(inner));
    arena.set_parent(inner_id, Some(card_id)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let inner_quad = data
        .quads
        .iter()
        .find(|quad| quad.rect == [0.0, 0.0, 200.0, 120.0] && quad.clip_mask.is_some())
        .expect("the child draws, cut to the card");
    assert_eq!(
        inner_quad.clip_mask,
        Some(GuiClipMask {
            rect: GuiClipRect {
                x: 0.0,
                y: 0.0,
                w: 200.0,
                h: 120.0
            },
            radii: [16.0; 4],
            rotation: None,
            transform: None,
        }),
        "the child carries the card's region and the card's corners"
    );

    let card_quad = data.quads.first().expect("the card draws first");
    assert_eq!(card_quad.clip_mask, None);
    assert_eq!(card_quad.corner_radii, [16.0; 4]);

    let mut plain = GuiObjectComponent::new(GuiObjectKind::Frame);
    plain.size = card_quad.rect.map(|_| UDimValue {
        scale: 1.0,
        offset: 0,
    })[..2]
        .try_into()
        .unwrap();
    plain.border_size_pixel = 0;
    plain.clips_descendants = true;
    let plain_id = arena.allocate(ClassId::Frame, "Plain", InstanceComponent::GuiObject(plain));
    arena.set_parent(plain_id, Some(screen)).unwrap();
    let child = arena.allocate(
        ClassId::Frame,
        "PlainChild",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::Frame)),
    );
    arena.set_parent(child, Some(plain_id)).unwrap();
    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert!(
        data.quads
            .iter()
            .filter(|quad| quad.clip_mask.is_some())
            .count()
            == 1,
        "only the rounded card's child needs a rounded clip"
    );
}

fn scene_world(width: i32, height: i32, edit: impl FnOnce(&mut SceneProperties)) -> (World, u64) {
    let mut world = World::new();
    let player_gui = world
        .create_instance(ClassId::PlayerUI)
        .expect("a PlayerUI");
    let screen = world
        .create_instance(ClassId::ScreenGui)
        .expect("a ScreenGui");
    world.set_instance_parent(screen, Some(player_gui));
    let scene = world
        .create_instance(ClassId::SceneFrame)
        .expect("a SceneFrame");
    world.set_instance_parent(scene, Some(screen));
    world.instances_mut().edit_gui(scene, |gui| {
        gui.size = [
            UDimValue {
                scale: 0.0,
                offset: width,
            },
            UDimValue {
                scale: 0.0,
                offset: height,
            },
        ];
        gui.background_transparency = 1.0;
        gui.border_size_pixel = 0;
        edit(gui.scene.as_mut().expect("a SceneFrame has a scene"));
    });
    let ball = world.spawn(asterune_runtime::world_api::Object::block());
    world.set_instance_parent(ball, Some(scene));
    world
        .object_mut(ball)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = asterune_runtime::instance::object::GeometrySource::Primitive(
        asterune_runtime::instance::object::Shape::Ball,
    );
    world
        .object_mut(ball)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = glam::Vec3::splat(2.0);
    world
        .object_mut(ball)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .material = 6;
    world
        .object_mut(ball)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.9, 0.2, 0.2, 1.0];
    (world, scene)
}

#[test]
fn scene_frame_emits_view_and_quad() {
    let (world, scene) = scene_world(64, 48, |_| {});
    let data = GuiRenderData::from_arena(world.instances(), (800, 600), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.scene_views.len(), 1);
    let view = &data.scene_views[0];
    assert_eq!(view.instance_id, scene);
    assert_eq!(view.pixels, (64, 48));
    assert_eq!(view.parts.len(), 1);
    assert_eq!(view.parts[0].material, 6);

    let quads: Vec<_> = data
        .quads
        .iter()
        .filter(|quad| matches!(quad.surface, GuiSurface::Scene { .. }))
        .collect();
    assert_eq!(quads.len(), 1, "one element, one scene quad");
    assert!(matches!(quads[0].surface, GuiSurface::Scene { view: 0 }));
    assert_eq!(quads[0].rect, [0.0, 0.0, 64.0, 48.0]);
}

#[test]
fn gui_panels_render_embedded_scene_frames() {
    let (world, _) = scene_world(64, 48, |_| {});
    let data = GuiRenderData::from_arena(world.instances(), (128, 96), (0.0, 0.0, 0.0, 0.0));
    let Ok(mut gfx) = Gfx::new_offscreen(128, 96) else {
        return;
    };
    let image = PanelImage::new(&gfx.device, gfx.frame_format(), (128, 96));
    gfx.set_gui_target_size(Some((128, 96)));
    gfx.render_gui_panel(&image.texture, &data).unwrap();
    assert_eq!(gfx.scene_draws(), 1, "the panel must render its SceneFrame");
    assert!(gfx.scene_geometry_count() > 0);
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
}

#[test]
fn scene_frame_resolution_scales_and_caps() {
    let (world, _) = scene_world(100, 50, |scene| scene.resolution = 2.0);
    let data = GuiRenderData::from_arena(world.instances(), (800, 600), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.scene_views[0].pixels, (200, 100));

    let (world, _) = scene_world(900, 300, |scene| scene.resolution = 4.0);
    let data = GuiRenderData::from_arena(world.instances(), (4000, 2000), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.scene_views[0].pixels, (2048, 1200));
}

#[test]
fn scene_frame_tint_and_transparency() {
    let (world, _) = scene_world(64, 64, |scene| {
        scene.tint = [1.0, 0.0, 0.0];
        scene.tint_transparency = 0.25;
    });
    let data = GuiRenderData::from_arena(world.instances(), (800, 600), (0.0, 0.0, 0.0, 0.0));
    let quad = data
        .quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Scene { .. }))
        .expect("a scene quad");
    assert_eq!(quad.color[0], 1.0);
    assert!((quad.color[3] - 0.75).abs() < 1e-4);

    let (world, _) = scene_world(64, 64, |scene| scene.tint_transparency = 1.0);
    let data = GuiRenderData::from_arena(world.instances(), (800, 600), (0.0, 0.0, 0.0, 0.0));
    assert!(
        data.scene_views.is_empty(),
        "a scene nobody can see is a scene nobody renders"
    );
}

#[test]
fn billboards_outside_world_draw_nothing() {
    let mut world = World::new();
    let part = world.spawn(asterune_runtime::world_api::Object::block());
    let world_root = world.world_root_id();
    world
        .try_set_instance_parent(part, Some(world_root))
        .unwrap();
    {
        let pose = asterune_runtime::instance::object::Pose::new(
            glam::Vec3::new(0.0, 0.0, -6.0),
            world.world_pose(part).unwrap().rotation,
        );
        world.instances_mut().set_world_frame(part, pose);
    }
    let billboard = world.create_instance(ClassId::BillboardGui).unwrap();
    if let Some(node) = world.node_mut(billboard)
        && let InstanceComponent::GuiLayer(layer) = &mut node.component
    {
        layer.size = [
            UDimValue {
                scale: 0.0,
                offset: 100,
            },
            UDimValue {
                scale: 0.0,
                offset: 40,
            },
        ];
    }
    world
        .instances_mut()
        .set_parent(billboard, Some(part))
        .unwrap();
    let frame = world.create_instance(ClassId::Frame).unwrap();
    world
        .instances_mut()
        .set_parent(frame, Some(billboard))
        .unwrap();
    let view_proj =
        glam::camera::rh::proj::directx::perspective(90_f32.to_radians(), 1.0, 0.1, 100.0);
    let camera = WorldLayerCamera::unobstructed(glam::Vec3::ZERO);
    let drawn = |world: &World| {
        collect_world_layer_layouts(world.instances(), (400, 400), view_proj, &camera)
            .drawn
            .iter()
            .any(|rect| rect.instance_id == frame)
    };
    assert!(drawn(&world), "a billboard on a world part shows");
    let storage = world
        .data_model
        .get_service(ClassId::Server)
        .expect("Server");
    world.try_set_instance_parent(part, Some(storage)).unwrap();
    assert!(!drawn(&world), "one on a part in Server does not");
}

#[test]
fn scrollbar_overlays_frame_content() {
    let px = |offset: i32| UDimValue { scale: 0.0, offset };
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut scroller = GuiObjectComponent::new(GuiObjectKind::ScrollingFrame);
    scroller.size = [px(200), px(100)];
    scroller.background_transparency = 1.0;
    scroller.border_size_pixel = 0;
    let scrolling = scroller.scrolling.as_mut().unwrap();
    scrolling.canvas_size = [px(0), px(400)];
    scrolling.scroll_bar_color = [1.0, 0.0, 0.0];
    let scroller = arena.allocate(
        ClassId::ScrollingFrame,
        "Scroller",
        InstanceComponent::GuiObject(scroller),
    );
    arena.set_parent(scroller, Some(screen)).unwrap();
    let mut band = GuiObjectComponent::new(GuiObjectKind::Frame);
    band.size = [
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
        px(40),
    ];
    band.background_color = [0.0, 0.0, 1.0];
    band.background_transparency = 0.0;
    band.border_size_pixel = 0;
    let band = arena.allocate(ClassId::Frame, "Band", InstanceComponent::GuiObject(band));
    arena.set_parent(band, Some(scroller)).unwrap();
    let mut after = GuiObjectComponent::new(GuiObjectKind::Frame);
    after.size = [px(10), px(10)];
    after.background_color = [0.0, 1.0, 0.0];
    after.background_transparency = 0.0;
    after.border_size_pixel = 0;
    after.layout_order = 5;
    after.z_index = 2;
    let after = arena.allocate(ClassId::Frame, "After", InstanceComponent::GuiObject(after));
    arena.set_parent(after, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let index_of = |rgb: [f32; 3]| {
        data.quads
            .iter()
            .position(|quad| {
                quad.color[0] == rgb[0] && quad.color[1] == rgb[1] && quad.color[2] == rgb[2]
            })
            .unwrap_or_else(|| panic!("a quad coloured {rgb:?}"))
    };
    let bar = index_of([1.0, 0.0, 0.0]);
    assert!(
        bar > index_of([0.0, 0.0, 1.0]),
        "the bar draws over the band"
    );
    assert!(
        bar < index_of([0.0, 1.0, 0.0]),
        "and under what comes after the frame"
    );
}

#[test]
fn line_component_draws_points_from_element() {
    let mut scene = PaintScene::new();
    let frame = scene.surface("Canvas", None, [100.0, 50.0, 1.0, 1.0], [0.0; 3], 0.0, 0.0);
    scene.decorate(frame, asterune_runtime::gui::GuiLayoutKind::Line, |line| {
        line.line_points = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]];
        line.stroke_thickness = 4.0;
        line.stroke_color = [1.0, 0.0, 0.0];
        line.glow = 6.0;
    });
    let data = GuiRenderData::from_arena(&scene.arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.paths.len(), 1, "one path");
    let quad = data
        .quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Path { path: 0 }))
        .expect("its quad");
    let reach = 2.0 + 6.0 + 1.5;
    assert_eq!(
        quad.rect,
        [
            100.0 - reach,
            50.0 - reach,
            40.0 + reach * 2.0,
            30.0 + reach * 2.0
        ]
    );
    let path = &data.paths[0];
    let on_screen: Vec<[f32; 2]> = path
        .points
        .iter()
        .map(|point| [quad.rect[0] + point[0], quad.rect[1] + point[1]])
        .collect();
    assert_eq!(on_screen, vec![[100.0, 50.0], [140.0, 50.0], [140.0, 80.0]]);
    assert_eq!(path.color, [1.0, 0.0, 0.0, 1.0]);
    assert!(!path.closed && path.fill[3] == 0.0, "open, so unfilled");
}

#[test]
fn hidden_or_disabled_line_skips_draw() {
    let mut scene = PaintScene::new();
    let off = scene.surface("Off", None, [0.0, 0.0, 1.0, 1.0], [0.0; 3], 0.0, 0.0);
    scene.decorate(off, asterune_runtime::gui::GuiLayoutKind::Line, |line| {
        line.line_points = vec![[0.0, 0.0], [10.0, 0.0]];
        line.enabled = false;
    });
    let unseen = scene.surface("Unseen", None, [0.0, 0.0, 1.0, 1.0], [0.0; 3], 0.0, 0.0);
    scene.decorate(unseen, asterune_runtime::gui::GuiLayoutKind::Line, |line| {
        line.line_points = vec![[0.0, 0.0], [10.0, 0.0]];
        line.stroke_transparency = 1.0;
    });
    let data = GuiRenderData::from_arena(&scene.arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert!(data.paths.is_empty());
}

#[test]
fn label_padding_insets_text() {
    use asterune_runtime::gui::{GuiLayoutComponent, GuiLayoutKind};
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.position = [
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
        UDimValue {
            scale: 0.0,
            offset: 30,
        },
    ];
    label.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 50,
        },
    ];
    let text = label.text.as_mut().unwrap();
    text.text = "Padded".to_owned();
    text.text_x_alignment = TextXAlignment::Left;
    let label_id = arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(label_id, Some(screen)).unwrap();
    let mut padding = GuiLayoutComponent::new(GuiLayoutKind::Padding);
    padding.padding_left = UDimValue {
        scale: 0.0,
        offset: 12,
    };
    padding.padding_top = UDimValue {
        scale: 0.0,
        offset: 4,
    };
    padding.padding_right = UDimValue {
        scale: 0.0,
        offset: 8,
    };
    padding.padding_bottom = UDimValue {
        scale: 0.1,
        offset: 0,
    };
    arena.add_gui_component(label_id, padding).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.text_runs.len(), 1);
    assert_eq!(data.text_runs[0].rect, [52.0, 34.0, 180.0, 41.0]);
}

#[test]
fn skew_shears_subtree_and_text() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let px = |offset| UDimValue { scale: 0.0, offset };
    let mut button = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    button.position = [px(100), px(100)];
    button.size = [px(200), px(40)];
    button.skew = [0.25, 0.0];
    button.text.as_mut().unwrap().text = "slanted".to_owned();
    let button_id = arena.allocate(
        ClassId::TextLabel,
        "Button",
        InstanceComponent::GuiObject(button),
    );
    arena.set_parent(button_id, Some(screen)).unwrap();
    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.size = [px(10), px(10)];
    child.background_color = [1.0, 0.0, 0.0];
    let child_id = arena.allocate(ClassId::Frame, "Child", InstanceComponent::GuiObject(child));
    arena.set_parent(child_id, Some(button_id)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    let moved = |rect: [f32; 4], point: [f32; 2]| {
        let quad = data
            .quads
            .iter()
            .find(|quad| quad.rect == rect)
            .expect("a quad");
        quad.transform.expect("sheared").apply(point)
    };
    assert_eq!(
        moved([100.0, 100.0, 200.0, 40.0], [100.0, 100.0]),
        [105.0, 100.0]
    );
    assert_eq!(
        moved([100.0, 100.0, 200.0, 40.0], [300.0, 140.0]),
        [295.0, 140.0]
    );
    assert_eq!(
        moved([100.0, 100.0, 10.0, 10.0], [100.0, 110.0]),
        [102.5, 110.0],
        "the child shears with it, about the parent's centre"
    );
    assert!(
        data.text_runs.iter().all(|run| run.transform.is_some()),
        "its text slants too"
    );

    let prepared = prepare_instances(&data.quads, &[], (640, 480), &[]);
    assert!(
        prepared
            .instances
            .iter()
            .any(|instance| instance.transform == [1.0, -0.25, 0.0, 1.0]
                && instance.transform_offset == [30.0, 0.0, 0.0, 0.0]),
        "the shear reaches the GPU instance"
    );
}
