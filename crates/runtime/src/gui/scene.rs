use glam::{Quat, Vec3};

use super::SceneProperties;
use crate::enums::{SCENE_FRAMING_MANUAL, SCENE_FRAMING_ORBIT};
use crate::instance::object::{Geometry, ObjectComponent, Renderable};
use crate::instance::{InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Copy)]
pub struct SceneItem<'a> {
    pub id: InstanceId,
    pub position: Vec3,
    pub rotation: Quat,
    pub object: &'a ObjectComponent,
    pub geometry: &'a Geometry,
    pub renderable: &'a Renderable,
}

impl SceneItem<'_> {
    pub fn size(&self) -> Vec3 {
        self.geometry.size
    }
}

pub fn scene_parts(arena: &InstanceArena, id: InstanceId) -> Vec<SceneItem<'_>> {
    arena
        .descendants(id)
        .into_iter()
        .filter_map(|child| {
            let object = arena.object(child)?;
            let geometry = object.geometry.as_ref()?;
            let renderable = object
                .renderable
                .as_ref()
                .filter(|r| r.transparency < 0.999)?;
            let pose = arena.world_pose(child)?;
            Some(SceneItem {
                id: child,
                position: pose.position,
                rotation: pose.rotation,
                object,
                geometry,
                renderable,
            })
        })
        .collect()
}

pub fn scene_content_bounds(arena: &InstanceArena, id: InstanceId) -> Option<(Vec3, Vec3)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for part in scene_parts(arena, id) {
        let half = part.size() * 0.5;
        let axes = glam::Mat3::from_quat(part.rotation);
        let extent = Vec3::new(
            axes.x_axis.abs().dot(half),
            axes.y_axis.abs().dot(half),
            axes.z_axis.abs().dot(half),
        );
        min = min.min(part.position - extent);
        max = max.max(part.position + extent);
    }
    (min.is_finite() && max.is_finite()).then(|| ((min + max) * 0.5, max - min))
}

pub fn scene_camera(
    arena: &InstanceArena,
    id: InstanceId,
    scene: &SceneProperties,
    aspect: f32,
) -> (Vec3, Quat, f32) {
    let field_of_view = scene.field_of_view.clamp(1.0, 120.0);
    if let Some(camera) = scene.current_camera
        && let Some(node) = arena.get(camera)
        && let InstanceComponent::Camera(component) = &node.component
    {
        return (
            component.position,
            component.rotation.normalize(),
            component.field_of_view.clamp(1.0, 120.0),
        );
    }

    let rotation = match scene.framing {
        SCENE_FRAMING_ORBIT => Quat::from_rotation_y(scene.orbit_angle) * scene.camera_rotation,
        _ => scene.camera_rotation,
    }
    .normalize();

    if scene.framing == SCENE_FRAMING_MANUAL {
        return (scene.camera_position, rotation, field_of_view);
    }

    let Some((center, size)) = scene_content_bounds(arena, id) else {
        return (scene.camera_position, rotation, field_of_view);
    };
    let radius = (size.length() * 0.5).max(0.01);
    let half_vertical = (field_of_view.to_radians() * 0.5).max(0.01);
    let half_horizontal = (half_vertical.tan() * aspect.max(0.01)).atan().max(0.01);
    let distance =
        radius * scene.framing_padding.max(1.0) / half_vertical.min(half_horizontal).sin();
    let forward = rotation * Vec3::NEG_Z;
    (center - forward * distance, rotation, field_of_view)
}

pub fn advance_scene_orbits(arena: &mut InstanceArena, dt: f32) -> bool {
    let special = arena.gui_special_ids();
    if special.scene_frames.is_empty() {
        return false;
    }
    let mut moved = false;
    for id in special.scene_frames.iter().copied() {
        let orbiting = matches!(
            arena.get(id).map(|node| &node.component),
            Some(InstanceComponent::GuiObject(gui))
                if gui.scene.as_ref().is_some_and(|scene| {
                    scene.framing == SCENE_FRAMING_ORBIT && scene.orbit_speed != 0.0
                })
        );
        if !orbiting {
            continue;
        }
        arena.edit_gui(id, |gui| {
            if let Some(scene) = gui.scene.as_mut() {
                let turn = std::f32::consts::TAU;
                scene.orbit_angle =
                    (scene.orbit_angle + scene.orbit_speed.to_radians() * dt).rem_euclid(turn);
            }
        });
        moved = true;
    }
    moved
}

pub fn scene_signature(
    arena: &InstanceArena,
    id: InstanceId,
    scene: &SceneProperties,
    pixel_size: (u32, u32),
) -> u64 {
    let mut hash = Fnv::new();

    hash.u64(u64::from(pixel_size.0) << 32 | u64::from(pixel_size.1));
    hash.u64(u64::from(scene.redraw_request));
    hash.vec3(scene.camera_position);
    hash.vec3(scene.camera_rotation.xyz());
    hash.f32(scene.camera_rotation.w);
    hash.f32(scene.field_of_view);
    hash.u64(scene.current_camera.unwrap_or(0));
    hash.u64(u64::from(scene.framing));
    hash.f32(scene.framing_padding);
    hash.f32(scene.orbit_angle);
    hash.vec3(Vec3::from_array(scene.ambient));
    hash.vec3(Vec3::from_array(scene.light_color));
    hash.vec3(scene.light_direction);
    hash.f32(scene.brightness);
    hash.u64(u64::from(scene.environment));
    hash.f32(scene.resolution);

    if let Some(camera) = scene.current_camera
        && let Some(node) = arena.get(camera)
        && let InstanceComponent::Camera(component) = &node.component
    {
        hash.vec3(component.position);
        hash.vec3(component.rotation.xyz());
        hash.f32(component.field_of_view);
    }

    for part in scene_parts(arena, id) {
        hash.u64(part.id);
        hash.vec3(part.position);
        hash.vec3(part.rotation.xyz());
        hash.f32(part.rotation.w);
        hash.vec3(part.size());
        let look = part.renderable;
        for channel in look.color {
            hash.f32(channel);
        }
        hash.f32(look.transparency);
        hash.f32(look.reflectance);
        hash.u64(u64::from(look.material));
        hash.str(look.material_asset());
        hash.str(look.texture());
        hash.u64(part.geometry.collision_key());
        hash.u64(u64::from(look.render_layer));
    }
    hash.0
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn u64(&mut self, value: u64) {
        self.0 ^= value;
        self.0 = self.0.wrapping_mul(0x100_0000_01b3);
    }

    fn str(&mut self, value: &str) {
        for byte in value.as_bytes() {
            self.u64(u64::from(*byte));
        }
        self.u64(value.len() as u64);
    }

    fn f32(&mut self, value: f32) {
        self.u64(u64::from(value.to_bits()));
    }

    fn vec3(&mut self, value: Vec3) {
        self.f32(value.x);
        self.f32(value.y);
        self.f32(value.z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;
    use crate::instance::ClassId;
    use crate::instance::object::Shape;

    fn scene_with_ball(position: Vec3, size: Vec3) -> (World, InstanceId, InstanceId) {
        let mut world = World::new();
        let screen = world
            .create_instance(ClassId::ScreenGui)
            .expect("a ScreenGui");
        let frame = world
            .create_instance(ClassId::SceneFrame)
            .expect("a SceneFrame");
        world.set_instance_parent(frame, Some(screen));
        let ball = world.spawn_under(
            crate::world_api::Object::block()
                .anchored()
                .shape(Shape::Ball)
                .size(size)
                .at(position),
            frame,
        );
        (world, frame, ball)
    }

    fn scene_of(world: &World, frame: InstanceId) -> SceneProperties {
        match &world.node(frame).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui
                .scene
                .as_deref()
                .copied()
                .expect("a SceneFrame has a scene"),
            _ => panic!("not a GuiObject"),
        }
    }

    #[test]
    fn scene_draws_descendants() {
        let (mut world, frame, ball) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        let _elsewhere = world.spawn(crate::world_api::Object::block());
        let parts = scene_parts(world.instances(), frame);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].id, ball);
        assert!(
            world.objects().all(|(id, _)| id != ball),
            "a SceneFrame's contents are not in the World"
        );
    }

    #[test]
    fn invisible_parts_excluded() {
        let (mut world, frame, ball) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        world
            .object_mut(ball)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .transparency = 1.0;
        assert!(scene_parts(world.instances(), frame).is_empty());
        assert_eq!(scene_content_bounds(world.instances(), frame), None);
    }

    #[test]
    fn content_bounds_use_rotated_extent() {
        let (mut world, frame, ball) = scene_with_ball(Vec3::ZERO, Vec3::new(10.0, 1.0, 1.0));
        {
            let mut at = world.world_pose(ball).unwrap();
            at.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
            world.set_object_world_frame(ball, "Transform", at).unwrap();
        }
        let (center, size) =
            scene_content_bounds(world.instances(), frame).expect("one visible part");
        assert!(center.length() < 1e-4, "centred on the part: {center:?}");
        assert!(
            size.y > 7.0,
            "the rotated extent is taller than 1: {size:?}"
        );
        assert!(
            (size.x - size.y).abs() < 1e-3,
            "and square about it: {size:?}"
        );
    }

    #[test]
    fn fit_camera_contains_contents() {
        let (world, frame, _) = scene_with_ball(Vec3::new(4.0, 9.0, -3.0), Vec3::splat(2.0));
        let scene = scene_of(&world, frame);
        let (eye, rotation, field_of_view) = scene_camera(world.instances(), frame, &scene, 1.0);

        let forward = rotation * Vec3::NEG_Z;
        let to_center = (Vec3::new(4.0, 9.0, -3.0) - eye).normalize();
        assert!(
            forward.dot(to_center) > 0.999,
            "the fitted camera does not point at the contents: {forward:?} vs {to_center:?}"
        );

        let distance = (Vec3::new(4.0, 9.0, -3.0) - eye).length();
        let radius = Vec3::splat(2.0).length() * 0.5;
        let half_angle = (radius / distance).asin().to_degrees();
        assert!(
            half_angle < field_of_view * 0.5,
            "the contents overflow the lens: {half_angle} vs {}",
            field_of_view * 0.5
        );
    }

    #[test]
    fn fit_camera_backs_off_for_narrow_frame() {
        let (world, frame, _) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        let scene = scene_of(&world, frame);
        let (wide, ..) = scene_camera(world.instances(), frame, &scene, 2.0);
        let (square, ..) = scene_camera(world.instances(), frame, &scene, 1.0);
        let (narrow, ..) = scene_camera(world.instances(), frame, &scene, 0.4);
        assert!(narrow.length() > square.length());
        assert!((wide.length() - square.length()).abs() < 1e-3);
    }

    #[test]
    fn manual_framing_uses_given_camera() {
        let (mut world, frame, _) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        world.instances_mut().edit_gui(frame, |gui| {
            let scene = gui.scene.as_mut().unwrap();
            scene.framing = crate::enums::SCENE_FRAMING_MANUAL;
            scene.camera_position = Vec3::new(1.0, 2.0, 3.0);
        });
        let scene = scene_of(&world, frame);
        let (eye, ..) = scene_camera(world.instances(), frame, &scene, 1.0);
        assert_eq!(eye, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn signature_tracks_drawn_state() {
        let (mut world, frame, ball) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        let signature = |world: &World| {
            let scene = scene_of(world, frame);
            scene_signature(world.instances(), frame, &scene, (64, 64))
        };
        let first = signature(&world);
        assert_eq!(first, signature(&world), "a still scene is still");

        {
            let mut at = world.world_pose(ball).unwrap();
            at.position = Vec3::new(0.0, 0.1, 0.0);
            world.set_object_world_frame(ball, "Transform", at).unwrap();
        }
        let moved = signature(&world);
        assert_ne!(first, moved, "a part moved");

        {
            let object = world.object_mut(ball).unwrap();
            object.renderable.as_mut().unwrap().material = 5;
            if let Some(collider) = object.collider.as_mut() {
                collider.material = 5;
            }
        }
        assert_ne!(moved, signature(&world), "the material changed");

        let opaque = signature(&world);
        world.instances_mut().edit_gui(frame, |gui| {
            let scene = gui.scene.as_mut().unwrap();
            scene.tint = [1.0, 0.0, 0.0];
            scene.tint_transparency = 0.5;
        });
        assert_eq!(opaque, signature(&world), "a tint is not a redraw");

        world.instances_mut().edit_gui(frame, |gui| {
            gui.scene.as_mut().unwrap().redraw_request += 1;
        });
        assert_ne!(opaque, signature(&world));

        let scene = scene_of(&world, frame);
        assert_ne!(
            scene_signature(world.instances(), frame, &scene, (64, 64)),
            scene_signature(world.instances(), frame, &scene, (65, 64)),
        );
    }

    #[test]
    fn orbit_framing_advances() {
        let (mut world, frame, _) = scene_with_ball(Vec3::ZERO, Vec3::splat(2.0));
        let arena = world.instances_mut();
        assert!(!advance_scene_orbits(arena, 0.5), "Fit does not turn");
        assert_eq!(scene_of(&world, frame).orbit_angle, 0.0);

        world.instances_mut().edit_gui(frame, |gui| {
            let scene = gui.scene.as_mut().unwrap();
            scene.framing = crate::enums::SCENE_FRAMING_ORBIT;
            scene.orbit_speed = 90.0;
        });
        assert!(advance_scene_orbits(world.instances_mut(), 1.0));
        let angle = scene_of(&world, frame).orbit_angle;
        assert!(
            (angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "ninety degrees a second for one second: {angle}"
        );

        for _ in 0..8 {
            advance_scene_orbits(world.instances_mut(), 1.0);
        }
        let angle = scene_of(&world, frame).orbit_angle;
        assert!((0.0..std::f32::consts::TAU).contains(&angle), "{angle}");
    }
}
