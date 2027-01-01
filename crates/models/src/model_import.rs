use asterune_mesh_import::scene::ImportedMaterial;
use asterune_mesh_import::texture::ImportedTexture;
use asterune_mesh_import::{
    ImportPlan, MAX_MORPHS, MAX_SKIN_BONES, PlanBone, PlanCamera, PlanClip, PlanLight,
    PlanLightKind, PlanNode, PlanPart, PlanSkeleton, PlanSkin,
};
use glam::{Quat, Vec3};

use asterune_runtime::animation::DEFAULT_KEYFRAME_NAME;
use asterune_runtime::instance::geometry::deform::{
    self, MAX_BONES, MeshDeformation, MorphTarget, SkinBone,
};
use asterune_runtime::instance::object::{
    Animator, BuiltinComponent, Collider, ColliderSource, Fidelity, Geometry, GeometrySource,
    ObjectComponent, Pose, Renderable,
};
use asterune_runtime::instance::{
    CameraComponent, ClassId, GeometryComponent, InstanceArena, InstanceComponent, InstanceId,
    JointComponent, JointKind, KeyframeComponent, KeyframeSequenceComponent, LightComponent,
    PoseComponent, SkyComponent, SurfaceAppearanceComponent,
};
use asterune_runtime::materials::{EMISSIVE_NITS_PER_SCENE_UNIT, MaterialChannels};

const _: () = assert!(MAX_SKIN_BONES <= MAX_BONES && MAX_MORPHS <= deform::MAX_MORPHS);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Grafted {
    pub root: InstanceId,
    pub parts: usize,
    pub clips: Vec<InstanceId>,
}

pub const IMPORTED_ROOT: &str = "RootPart";

pub fn graft_plan(
    arena: &mut InstanceArena,
    plan: &ImportPlan,
    parent: InstanceId,
    origin: Pose,
) -> Option<Grafted> {
    let mut grafted = graft(arena, &plan.root, parent, origin)?;
    if !plan.lights.is_empty() || !plan.cameras.is_empty() {
        let holder = grafted.root;
        grafted.parts += graft_lights(arena, &plan.lights, holder, origin);
        for camera in &plan.cameras {
            graft_camera(arena, camera, holder, origin);
        }
    }
    if let Some(skeleton) = plan.skeleton.as_ref() {
        bind_skins(arena, &plan.root, grafted.root, skeleton, origin);
        let rooted = plan.clips.iter().any(|clip| clip.moves_bone(skeleton.root));
        let (parts, names) = graft_skeleton(arena, skeleton, grafted.root, origin, rooted);
        grafted.parts += parts;
        if !plan.clips.is_empty() {
            grafted.clips = graft_clips(arena, &plan.clips, &names, grafted.root);
        }
    }
    Some(grafted)
}

pub fn graft(
    arena: &mut InstanceArena,
    node: &PlanNode,
    parent: InstanceId,
    origin: Pose,
) -> Option<Grafted> {
    let mut parts = 0usize;
    let root = build(arena, node, parent, origin, &mut parts)?;
    Some(Grafted {
        root,
        parts,
        clips: Vec::new(),
    })
}

fn build(
    arena: &mut InstanceArena,
    node: &PlanNode,
    parent: InstanceId,
    origin: Pose,
    parts: &mut usize,
) -> Option<InstanceId> {
    let name = if node.name.trim().is_empty() {
        "Model"
    } else {
        node.name.as_str()
    };

    let id = match (&node.part, node.children.is_empty()) {
        (Some(part), true) => {
            *parts += 1;
            make_part(arena, part, name, parent, origin)
        }
        (Some(part), false) => {
            let model = make_group(arena, node, name, parent, origin);
            *parts += 1;
            make_part(arena, part, name, model, origin);
            model
        }
        (None, _) => make_group(arena, node, name, parent, origin),
    };
    if node.part.is_some() && node.children.is_empty() {
        return Some(id);
    }
    for child in &node.children {
        build(arena, child, id, origin, parts)?;
    }
    Some(id)
}

fn bind_skins(
    arena: &mut InstanceArena,
    node: &PlanNode,
    id: InstanceId,
    skeleton: &PlanSkeleton,
    origin: Pose,
) {
    let mut under = arena.child_ids(id).to_vec().into_iter();
    if let Some(skin) = node.part.as_ref().and_then(|part| part.skin.as_ref()) {
        let drawn = if node.children.is_empty() {
            Some(id)
        } else {
            under.next()
        };
        if let Some(drawn) = drawn {
            bind_skin(arena, drawn, skin, skeleton, origin);
        }
    } else if node.part.is_some() && !node.children.is_empty() {
        under.next();
    }
    for (child, id) in node.children.iter().zip(under) {
        bind_skins(arena, child, id, skeleton, origin);
    }
}

fn bind_skin(
    arena: &mut InstanceArena,
    id: InstanceId,
    skin: &PlanSkin,
    skeleton: &PlanSkeleton,
    origin: Pose,
) {
    let Some(frame) = frame_of(arena, id) else {
        return;
    };
    let mut deformation = MeshDeformation {
        bones: skin
            .bones
            .iter()
            .filter_map(|bone| skeleton.bones.get(*bone))
            .map(|bone| {
                let (rest_position, rest_rotation) = compose(
                    invert(frame),
                    origin.mul(Pose::new(bone.position, bone.rotation)).into(),
                );
                SkinBone {
                    name: bone.name.clone(),
                    rest_position,
                    rest_rotation,
                }
            })
            .collect(),
        ..MeshDeformation::default()
    };
    for (slot, weights) in skin.weights.iter().enumerate() {
        deformation.set_vertex_weights(slot, weights);
    }
    if let Some(mesh) = arena
        .object_mut(id)
        .and_then(|object| object.geometry.as_mut())
        .and_then(|geometry| geometry.source.mesh_mut())
    {
        deformation.morphs = std::mem::take(&mut mesh.deformation_mut().morphs);
        *mesh.deformation_mut() = deformation;
    }
}

fn graft_skeleton(
    arena: &mut InstanceArena,
    skeleton: &PlanSkeleton,
    model: InstanceId,
    origin: Pose,
    rooted: bool,
) -> (usize, Vec<Vec<String>>) {
    let mut made: Vec<InstanceId> = Vec::with_capacity(skeleton.bones.len());
    let mut held = 0;
    for bone in &skeleton.bones {
        let id = make_bone(arena, bone, model, origin);
        for node in &bone.held {
            let _ = build(arena, node, id, origin, &mut held);
        }
        made.push(id);
    }
    let mut root_part = made.get(skeleton.root).copied();
    let mut extra = 0;
    if rooted && let (Some(bone), Some(object1)) = (skeleton.bones.get(skeleton.root), root_part) {
        let pivot = origin.mul(Pose::new(bone.pivot, bone.orientation)).into();
        let holder = PlanPart {
            mesh: asterune_geometry::EditableMesh::default(),
            position: bone.pivot,
            rotation: bone.orientation,
            size: Vec3::splat(0.5),
            color: [1.0; 3],
            transparency: 1.0,
            anchored: bone.anchored,
            material: None,
            surface: None,
            collision_only: false,
            can_collide: true,
            skin: None,
            morphs: Vec::new(),
        };
        let root = make_marker(arena, &holder, IMPORTED_ROOT, model, origin);
        extra = 1;
        if let (Some(from), Some(to)) = (frame_of(arena, root), frame_of(arena, object1)) {
            add_motor(
                arena,
                &bone.name,
                root,
                object1,
                compose(invert(from), pivot),
                compose(invert(to), pivot),
            );
        }
        root_part = Some(root);
    }
    if let Some(root) = root_part {
        let _ = arena.add_builtin(
            model,
            BuiltinComponent::Animator(Animator {
                stamp: 0,
                skeleton_root: Some(root),
            }),
        );
    }

    for (index, bone) in skeleton.bones.iter().enumerate() {
        let (Some(parent), Some(object1)) = (
            bone.parent.and_then(|parent| made.get(parent).copied()),
            made.get(index).copied(),
        ) else {
            continue;
        };
        let pivot = origin.mul(Pose::new(bone.pivot, bone.orientation)).into();
        let (Some(from), Some(to)) = (frame_of(arena, parent), frame_of(arena, object1)) else {
            continue;
        };
        add_motor(
            arena,
            &bone.name,
            parent,
            object1,
            compose(invert(from), pivot),
            compose(invert(to), pivot),
        );
    }

    let part_name = |index: usize| -> String {
        made.get(index)
            .and_then(|id| arena.get(*id))
            .map(|node| node.name.clone())
            .unwrap_or_default()
    };
    let paths = (0..skeleton.bones.len())
        .map(|index| {
            let mut path = Vec::new();
            let mut at = Some(index);
            let mut guard = 0;
            while let Some(bone) = at {
                path.push(part_name(bone));
                at = skeleton.bones[bone].parent;
                guard += 1;
                if guard > skeleton.bones.len() {
                    break;
                }
            }
            if rooted {
                path.push(IMPORTED_ROOT.to_owned());
            }
            path.reverse();
            path
        })
        .collect();
    (made.len() + extra + held, paths)
}

fn graft_lights(
    arena: &mut InstanceArena,
    lights: &[PlanLight],
    model: InstanceId,
    origin: Pose,
) -> usize {
    let mut folders: [Option<InstanceId>; 2] = [None, None];
    for light in lights {
        let slot = usize::from(light.from_surface);
        let folder = *folders[slot].get_or_insert_with(|| {
            let name = if light.from_surface {
                "Emissive Lights"
            } else {
                "Lights"
            };
            make_model(arena, name, model)
        });
        let holder = PlanPart {
            mesh: asterune_geometry::EditableMesh::default(),
            position: light.position,
            rotation: light.rotation,
            size: Vec3::splat(0.2),
            color: light.color,
            transparency: 1.0,
            anchored: true,
            material: None,
            surface: None,
            collision_only: false,
            can_collide: false,
            skin: None,
            morphs: Vec::new(),
        };
        let part = make_marker(arena, &holder, &light.name, folder, origin);
        let _ = arena.remove_builtin(
            part,
            asterune_runtime::instance::object::ComponentKind::Geometry,
        );
        let (class, angle, width, height) = match light.kind {
            PlanLightKind::Point => (ClassId::PointLight, 90.0, 4.0, 4.0),
            PlanLightKind::Spot { angle } => (ClassId::SpotLight, angle, 4.0, 4.0),
            PlanLightKind::Area { width, height } => (ClassId::AreaLight, 90.0, width, height),
        };
        let component = LightComponent {
            shadows: light.shadows,
            color: light.color.map(|channel| {
                let channel = channel.clamp(0.0, 1.0);
                if channel <= 0.0031308 {
                    channel * 12.92
                } else {
                    1.055 * channel.powf(1.0 / 2.4) - 0.055
                }
            }),
            brightness: light.brightness,
            range: light.range,
            angle,
            width,
            height,
            face: 5,
            ..LightComponent::default()
        };
        let id = arena.allocate(class, &light.name, InstanceComponent::Light(component));
        let _ = arena.set_parent(id, Some(part));
    }
    lights.len()
}

fn graft_camera(arena: &mut InstanceArena, camera: &PlanCamera, model: InstanceId, origin: Pose) {
    let placed = origin.mul(Pose::new(camera.position, camera.rotation));
    let (position, rotation) = (placed.position, placed.rotation);
    let component = CameraComponent {
        position,
        rotation,
        focus_position: position + rotation * Vec3::new(0.0, 0.0, -10.0),
        field_of_view: camera.fov.clamp(1.0, 120.0),
        ..CameraComponent::default()
    };
    let id = arena.allocate(
        ClassId::Camera,
        &camera.name,
        InstanceComponent::Camera(component),
    );
    let _ = arena.set_parent(id, Some(model));
}

pub fn apply_scene_lighting(arena: &mut InstanceArena, plan: &ImportPlan) -> bool {
    if plan.sun.is_none() && plan.environment.is_none() {
        return false;
    }
    let mut changed = false;
    let found = arena
        .iter()
        .find(|node| node.class == ClassId::Environment)
        .map(|node| node.id);
    let lighting = match found {
        Some(id) => id,
        None => {
            let Some(world) = arena
                .iter()
                .find(|node| node.class == ClassId::World)
                .map(|node| node.id)
            else {
                return false;
            };
            let id = arena.allocate(
                ClassId::Environment,
                "Environment",
                InstanceComponent::Environment(Default::default()),
            );
            let _ = arena.set_parent(id, Some(world));
            changed = true;
            id
        }
    };
    if let Some(sun) = &plan.sun
        && let Some((clock, latitude)) = sun_clock(sun.direction)
        && let Some(InstanceComponent::Environment(service)) =
            arena.get_mut(lighting).map(|node| &mut node.component)
    {
        let record = &mut service.record;
        record.clock_time = clock;
        record.geographic_latitude = latitude;
        changed = true;
        arena.notify_changed(lighting, "ClockTime");
        arena.notify_changed(lighting, "GeographicLatitude");
    }
    if (plan.sun.is_some() || plan.environment.is_some())
        && let Some(InstanceComponent::Environment(service)) =
            arena.get_mut(lighting).map(|node| &mut node.component)
    {
        let record = &mut service.record;
        record.style = asterune_runtime::enums::LIGHTING_STYLE_REALISTIC;
        record.global_shadows = plan.sun.as_ref().is_none_or(|sun| sun.shadows);
        record.exposure_mode = 1;
        changed = true;
        arena.notify_changed(lighting, "Style");
        arena.notify_changed(lighting, "GlobalShadows");
        arena.notify_changed(lighting, "ExposureMode");
    }
    if let Some(environment) = &plan.environment {
        use asterune_runtime::instance::object::{BuiltinComponent, ComponentKind};
        use asterune_runtime::instance::{Environment, EnvironmentComponent};
        let mut sky = match arena
            .environment_components(lighting)
            .and_then(|components| components.sky())
        {
            Some(sky) => sky.clone(),
            None => SkyComponent::default(),
        };
        sky.skybox_hdr = environment.texture.content_id.clone();
        sky.skybox_brightness = environment
            .brightness
            .clamp(0.0, SkyComponent::MAX_SKYBOX_BRIGHTNESS);
        sky.skybox_rotation = environment.rotation.rem_euclid(360.0);
        sky.celestial_bodies_shown = false;
        let component = BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(
            Environment::Sky(sky),
        )));
        if arena.has_builtin(lighting, ComponentKind::Sky) {
            arena.replace_builtin(lighting, component);
        } else {
            let _ = arena.add_builtin(lighting, component);
        }
        changed = true;
    }
    changed
}

pub fn sun_clock(toward: Vec3) -> Option<(f32, f32)> {
    let d = toward.normalize_or_zero();
    if !toward.is_finite() || d == Vec3::ZERO {
        return None;
    }
    let mut hour_angle = d.x.clamp(-1.0, 1.0).asin();
    let latitude = if d.y < 0.0 {
        hour_angle = std::f32::consts::PI - hour_angle;
        (-d.z).atan2(-d.y).to_degrees()
    } else {
        d.z.atan2(d.y).to_degrees()
    };
    let clock = 12.0 + hour_angle * 24.0 / std::f32::consts::TAU;
    Some((clock.rem_euclid(24.0), latitude))
}

fn add_motor(
    arena: &mut InstanceArena,
    name: &str,
    object0: InstanceId,
    object1: InstanceId,
    c0: (Vec3, Quat),
    c1: (Vec3, Quat),
) {
    let joint = arena.allocate(
        ClassId::Motor6D,
        name.to_owned(),
        InstanceComponent::Joint(JointComponent::new(JointKind::Motor6D)),
    );
    if let Some(node) = arena.get_mut(joint)
        && let InstanceComponent::Joint(motor) = &mut node.component
    {
        motor.object0 = Some(object0);
        motor.object1 = Some(object1);
        motor.c0_position = c0.0;
        motor.c0_rotation = c0.1;
        motor.c1_position = c1.0;
        motor.c1_rotation = c1.1;
    }
    let _ = arena.set_parent(joint, Some(object0));
}

fn graft_clips(
    arena: &mut InstanceArena,
    clips: &[PlanClip],
    paths: &[Vec<String>],
    model: InstanceId,
) -> Vec<InstanceId> {
    let folder = arena.allocate(ClassId::Folder, "Animations", InstanceComponent::None);
    let _ = arena.set_parent(folder, Some(model));
    let mut made = Vec::with_capacity(clips.len());
    for clip in clips {
        let sequence = arena.allocate(
            ClassId::KeyframeSequence,
            if clip.name.trim().is_empty() {
                "Animation"
            } else {
                clip.name.as_str()
            },
            InstanceComponent::KeyframeSequence(KeyframeSequenceComponent {
                looped: true,
                priority: 1,
            }),
        );
        let _ = arena.set_parent(sequence, Some(folder));
        for (frame, time) in clip.times.iter().enumerate() {
            let keyframe = arena.allocate(
                ClassId::Keyframe,
                DEFAULT_KEYFRAME_NAME,
                InstanceComponent::Keyframe(KeyframeComponent { time: *time }),
            );
            let _ = arena.set_parent(keyframe, Some(sequence));
            let mut poses: std::collections::BTreeMap<Vec<String>, InstanceId> = Default::default();
            for track in &clip.tracks {
                let Some(path) = paths.get(track.bone).filter(|path| !path.is_empty()) else {
                    continue;
                };
                let Some(&(position, rotation)) = track.keys.get(frame) else {
                    continue;
                };
                let scale = track.scales.get(frame).copied().unwrap_or(Vec3::ONE);
                let mut parent = keyframe;
                for depth in 1..=path.len() {
                    let prefix = path[..depth].to_vec();
                    let last = depth == path.len();
                    if let Some(existing) = poses.get(&prefix).copied() {
                        if last
                            && let Some(InstanceComponent::Pose(pose)) =
                                arena.get_mut(existing).map(|node| &mut node.component)
                        {
                            pose.position = position;
                            pose.rotation = rotation;
                            pose.scale = scale;
                            pose.weight = 1.0;
                        }
                        parent = existing;
                        continue;
                    }
                    let pose = PoseComponent {
                        position: if last { position } else { Vec3::ZERO },
                        rotation: if last { rotation } else { Quat::IDENTITY },
                        scale: if last { scale } else { Vec3::ONE },
                        weight: if last { 1.0 } else { 0.0 },
                        ..PoseComponent::default()
                    };
                    let id = arena.allocate(
                        ClassId::Pose,
                        path[depth - 1].clone(),
                        InstanceComponent::Pose(pose),
                    );
                    let _ = arena.set_parent(id, Some(parent));
                    poses.insert(prefix, id);
                    parent = id;
                }
            }
        }
        made.push(sequence);
    }
    made
}

fn frame_of(arena: &InstanceArena, id: InstanceId) -> Option<(Vec3, Quat)> {
    arena.world_pose(id).map(Into::into)
}

fn compose(a: (Vec3, Quat), b: (Vec3, Quat)) -> (Vec3, Quat) {
    (a.0 + a.1 * b.0, (a.1 * b.1).normalize())
}

fn invert(a: (Vec3, Quat)) -> (Vec3, Quat) {
    let rotation = a.1.inverse();
    (rotation * -a.0, rotation)
}

fn make_object(
    arena: &mut InstanceArena,
    plan: &PlanPart,
    name: &str,
    parent: InstanceId,
    origin: Pose,
    components: Vec<BuiltinComponent>,
) -> InstanceId {
    let id = arena.allocate(
        ClassId::Object,
        name,
        InstanceComponent::Object(ObjectComponent::default()),
    );
    for builtin in components {
        let _ = arena.add_builtin(id, builtin);
    }
    arena.set_world_frame(id, origin.mul(Pose::new(plan.position, plan.rotation)));
    let _ = arena.set_parent(id, Some(parent));
    id
}

fn look_of(plan: &PlanPart) -> Renderable {
    Renderable {
        color: [plan.color[0], plan.color[1], plan.color[2], 1.0],
        transparency: plan.transparency,
        ..Renderable::default()
    }
}

fn make_bone(
    arena: &mut InstanceArena,
    bone: &PlanBone,
    parent: InstanceId,
    origin: Pose,
) -> InstanceId {
    let id = arena.allocate(
        ClassId::Object,
        &bone.name,
        InstanceComponent::Object(ObjectComponent::default()),
    );
    let mut components = vec![BuiltinComponent::Geometry(Geometry::primitive(
        asterune_runtime::instance::object::Shape::Block,
        bone.size,
    ))];
    if bone.can_collide {
        components.push(BuiltinComponent::Collider(Collider::default()));
    }
    if !bone.anchored && !bone.marker {
        components.push(BuiltinComponent::RigidBody(Box::default()));
    }
    for builtin in components {
        let _ = arena.add_builtin(id, builtin);
    }
    arena.set_world_frame(id, origin.mul(Pose::new(bone.position, bone.rotation)));
    let _ = arena.set_parent(id, Some(parent));
    id
}

fn make_marker(
    arena: &mut InstanceArena,
    plan: &PlanPart,
    name: &str,
    parent: InstanceId,
    origin: Pose,
) -> InstanceId {
    let mut components = vec![BuiltinComponent::Geometry(Geometry::primitive(
        asterune_runtime::instance::object::Shape::Block,
        plan.size,
    ))];
    if plan.transparency < 1.0 {
        components.push(BuiltinComponent::Renderable(look_of(plan)));
    }
    make_object(arena, plan, name, parent, origin, components)
}

fn make_model(arena: &mut InstanceArena, name: &str, parent: InstanceId) -> InstanceId {
    let id = arena.allocate(
        ClassId::Object,
        name,
        InstanceComponent::Object(ObjectComponent::default()),
    );
    let _ = arena.set_parent(id, Some(parent));
    id
}

fn make_group(
    arena: &mut InstanceArena,
    node: &PlanNode,
    name: &str,
    parent: InstanceId,
    origin: Pose,
) -> InstanceId {
    let id = make_model(arena, name, parent);
    arena.set_world_frame(id, origin.mul(Pose::new(node.position, node.rotation)));
    id
}

fn make_part(
    arena: &mut InstanceArena,
    plan: &PlanPart,
    name: &str,
    parent: InstanceId,
    origin: Pose,
) -> InstanceId {
    let mut mesh = GeometryComponent::from_mesh(plan.mesh.clone());
    if !plan.morphs.is_empty() {
        mesh.deformation_mut().morphs = plan
            .morphs
            .iter()
            .map(|morph| MorphTarget {
                name: morph.name.clone(),
                deltas: morph.deltas.clone(),
                weight: morph.weight,
            })
            .collect();
    }
    let geometry = Geometry {
        stamp: 0,
        size: plan.size,
        source: GeometrySource::Mesh(Box::new(mesh)),
    };
    let mut components = vec![BuiltinComponent::Geometry(geometry)];
    if !plan.collision_only {
        let mut look = look_of(plan);
        // These surfaces are drawn without an opaque shadow in the renderer;
        // the CPU light grid must not treat their geometry as opaque either.
        if plan
            .surface
            .as_ref()
            .is_some_and(|material| material.alpha_mode == 3 || material.transmission > 0.0)
        {
            look.cast_shadow = false;
        }
        look.surface = plan
            .surface
            .as_ref()
            .map(|material| Box::new(surface_of(material)));
        components.push(BuiltinComponent::Renderable(look));
    }
    if plan.can_collide || plan.collision_only {
        components.push(BuiltinComponent::Collider(Collider {
            source: ColliderSource::FromGeometry {
                fidelity: Fidelity::Exact,
            },
            can_query: !plan.collision_only,
            ..Collider::default()
        }));
    }
    if !plan.anchored {
        components.push(BuiltinComponent::RigidBody(Box::default()));
    }
    make_object(arena, plan, name, parent, origin, components)
}

fn surface_of(material: &ImportedMaterial) -> SurfaceAppearanceComponent {
    let content = |texture: &Option<ImportedTexture>| {
        texture
            .as_ref()
            .map(|t| t.content_id.clone())
            .unwrap_or_default()
    };
    let strength = material.emissive.into_iter().fold(0.0f32, f32::max);
    let transmissive = material.transmission > 0.0;
    SurfaceAppearanceComponent {
        color_map: content(&material.color_texture),
        normal_map: content(&material.normal_texture),
        metalness_map: content(&material.metalness_texture),
        roughness_map: content(&material.roughness_texture),
        emissive_mask: content(&material.emissive_texture),
        occlusion_map: content(&material.occlusion_texture),
        metallic_roughness_map: content(&material.metallic_roughness_texture),
        roughness: material.roughness,
        metalness: material.metallic,
        alpha_mode: material.alpha_mode,
        alpha_cutoff: if material.base_color[3] > 0.0 {
            (material.alpha_cutoff / material.base_color[3]).min(2.0)
        } else if material.alpha_cutoff > 0.0 {
            2.0
        } else {
            0.0
        },
        double_sided: material.double_sided,
        normal_scale: material.normal_scale,
        occlusion_strength: material.occlusion_strength,
        channels: MaterialChannels {
            emissive_color: if strength > 0.0 {
                material.emissive.map(|v| v / strength)
            } else {
                [1.0; 3]
            },
            emissive_strength: strength * EMISSIVE_NITS_PER_SCENE_UNIT,
            transmission: material.transmission.clamp(0.0, 1.0),
            ior: if transmissive {
                material.ior.clamp(1.0, 3.0)
            } else {
                1.5
            },
            thickness: if transmissive { 0.05 } else { 0.2 },
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests;
