use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::world_api::Object;

use super::*;
use crate::editor_view::{EditorLook, EditorViewport};

fn viewport_with(objects: impl FnOnce(&mut World)) -> EditorViewport {
    let mut viewport = EditorViewport::new(160, 120).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    objects(&mut world);
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.set_grid_visible(false);
    viewport.scene.set_markers_visible(false);
    viewport.scene.look_at(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO);
    viewport.settle_camera();
    viewport
}

fn block(world: &mut World, at: Vec3, size: Vec3) -> InstanceId {
    let id = world.spawn(Object::block());
    world.set_instance_parent(id, Some(world.world_root_id()));
    let rotation = world.world_pose(id).unwrap().rotation;
    world.instances_mut().set_world_frame(
        id,
        asterune_game_core::instance::object::Pose::new(at, rotation),
    );
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = size;
    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.9, 0.2, 0.2, 1.0];
    world.object_mut(id).unwrap().body = None;
    id
}

fn red_pixels(frame: &super::super::EditorFrame) -> usize {
    frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| {
            u16::from(p[0]) > u16::from(p[1]) + 60 && u16::from(p[0]) > u16::from(p[2]) + 60
        })
        .count()
}

#[test]
fn far_clip_culls_distant_geometry() {
    let mut viewport = viewport_with(|world| {
        block(world, Vec3::new(0.0, 0.0, -60.0), Vec3::splat(12.0));
    });
    assert!(
        red_pixels(&viewport.render().unwrap()) > 100,
        "drawn at the default reach"
    );
    let mut feel = viewport.scene.camera_ref().feel();
    feel.far = Some(30.0);
    viewport.scene.camera_mut().set_feel(feel);
    assert_eq!(viewport.scene.view_distance(), 30.0);
    assert_eq!(
        red_pixels(&viewport.render().unwrap()),
        0,
        "66 m away, past a 30 m far clip"
    );
    feel.far = None;
    viewport.scene.camera_mut().set_feel(feel);
    assert!(
        red_pixels(&viewport.render().unwrap()) > 100,
        "back with the default"
    );
}

#[test]
fn close_up_keeps_front_face_visible() {
    let mut viewport = viewport_with(|world| {
        block(world, Vec3::ZERO, Vec3::ONE);
    });
    viewport.scene.look_at(Vec3::Z * 0.505, Vec3::ZERO);
    let visible = red_pixels(&viewport.render().unwrap());
    assert!(visible > 15_000, "5 mm from the face: {visible} red pixels");

    viewport.scene.zoom_at(-4000.0, 80.0, 60.0);
    assert!(viewport.eye().z < 0.502);
    assert!(red_pixels(&viewport.render().unwrap()) > 15_000);

    let mut feel = viewport.scene.camera_ref().feel();
    feel.near = 0.1;
    viewport.scene.camera_mut().set_feel(feel);
    assert_eq!(red_pixels(&viewport.render().unwrap()), 0);
}

#[test]
fn near_clip_is_kept_in_range() {
    let feel = crate::editor_view::camera::CameraFeel {
        near: 0.0,
        far: Some(f32::NAN),
        ..Default::default()
    };
    let sane = feel.sane();
    assert_eq!(sane.near, 0.001);
    assert_eq!(sane.far, None);
}

#[test]
fn overlays_add_lines() {
    let mut speaker = InstanceId::default();
    let viewport = &mut viewport_with(|world| {
        block(world, Vec3::ZERO, Vec3::ONE);
        speaker = block(world, Vec3::new(3.0, 0.0, 0.0), Vec3::ONE);
        let sound = world.create_instance(ClassId::Sound).unwrap();
        let _ = world.instances_mut().set_parent(sound, Some(speaker));
        if let Some(node) = world.node_mut(sound)
            && let InstanceComponent::Sound(sound) = &mut node.component
        {
            sound.max_distance = 8.0;
        }
    });
    let lines = |viewport: &EditorViewport| {
        let (occluded, unoccluded) = viewport.scene.overlay_counts();
        occluded + unoccluded
    };
    let none = lines(viewport);
    assert!(viewport.scene.set_shown("bounds", true));
    let bounds = lines(viewport);
    assert_eq!(bounds - none, 2 * 12 * 2, "a box per Object");
    assert!(viewport.scene.set_shown("soundRanges", true));
    let sounds = lines(viewport) - bounds;
    assert!(
        sounds >= 3 * 48 * 2,
        "three rings for the sound's reach: {sounds}"
    );
    assert!(viewport.scene.set_shown("lightRanges", true));
    assert_eq!(
        lines(viewport) - bounds - sounds,
        0,
        "no lights, no light ranges"
    );
    assert!(
        !viewport.scene.set_shown("teapots", true),
        "unknown overlays are refused"
    );
    viewport.scene.set_shown("bounds", false);
    viewport.scene.set_shown("soundRanges", false);
    assert_eq!(lines(viewport), none);
    assert_eq!(
        viewport.scene.shown(),
        marks::Shown {
            light_ranges: true,
            ..Default::default()
        }
    );
}

#[test]
fn studio_sun_matches_configured_angles() {
    for (azimuth, elevation) in [(0.0, 30.0), (90.0, 60.0), (225.0, 15.0), (300.0, 80.0)] {
        let look = EditorLook {
            studio: true,
            sun_azimuth: azimuth,
            sun_elevation: elevation,
            hdr: String::new(),
        };
        let lighting = look.lighting(&asterune_game_core::Lighting::default());
        let sun = sun_direction(lighting.clock_time, lighting.geographic_latitude);
        let up = sun.y.asin().to_degrees();
        let around = sun.x.atan2(-sun.z).to_degrees().rem_euclid(360.0);
        assert!((up - elevation).abs() < 0.01, "elevation {elevation}: {up}");
        assert!(
            (around - azimuth).abs() < 0.01,
            "azimuth {azimuth}: {around}"
        );
    }
}

#[test]
fn studio_lighting_preserves_scene_state() {
    let mut viewport = viewport_with(|world| {
        world.lighting.clock_time = 0.0;
        world.lighting.brightness = 0.0;
        world.lighting.ambient = [0.0; 3];
        world.lighting.outdoor_ambient = [0.0; 3];
        block(world, Vec3::ZERO, Vec3::splat(2.0));
    });
    let mean = |viewport: &mut EditorViewport| {
        let frame = viewport.render().unwrap();
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u64::from(p[0]))
            .sum::<u64>() as f64
            / (frame.rgba.len() / 4) as f64
    };
    let scene = mean(&mut viewport);
    viewport.scene.set_editor_look(EditorLook {
        studio: true,
        ..Default::default()
    });
    let studio = mean(&mut viewport);
    assert!(
        studio > scene + 20.0,
        "the studio light shows the block: {scene:.1} → {studio:.1}"
    );
    assert_eq!(
        viewport.scene.world().unwrap().lighting.brightness,
        0.0,
        "the scene keeps its own light"
    );
    viewport.scene.set_editor_look(EditorLook::default());
    assert!(
        (mean(&mut viewport) - scene).abs() < 2.0,
        "and the scene's light is back"
    );
}

#[test]
fn camera_preview_preserves_transform() {
    let mut camera = InstanceId::default();
    let mut viewport = viewport_with(|world| {
        camera = world.create_instance(ClassId::Camera).unwrap();
        let root = world.world_root_id();
        let _ = world.instances_mut().set_parent(camera, Some(root));
        if let Some(node) = world.node_mut(camera)
            && let InstanceComponent::Camera(lens) = &mut node.component
        {
            lens.position = Vec3::new(5.0, 4.0, 3.0);
            lens.rotation = Quat::from_rotation_y(0.5);
            lens.field_of_view = 40.0;
        }
    });
    assert!(viewport.scene.pilot(Some(camera)));
    viewport.settle_camera();
    let eye = viewport.scene.camera_ref().eye();
    assert!(
        eye.distance(Vec3::new(5.0, 4.0, 3.0)) < 0.01,
        "from the camera: {eye}"
    );
    assert!((viewport.scene.camera_ref().field_of_view().to_degrees() - 40.0).abs() < 0.01);
    viewport
        .scene
        .camera_mut()
        .look_at(Vec3::new(0.0, 9.0, 9.0), Vec3::ZERO, true);
    assert!(
        viewport.scene.pilot_writes().is_none(),
        "moving the view writes nothing to a Camera"
    );
}
