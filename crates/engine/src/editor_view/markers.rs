use asterune_game_core::World;
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use glam::{Quat, Vec3};

use super::overlay;
use crate::render::OverlayVertex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerShape {
    Sphere {
        range: f32,
    },
    Cone {
        direction: Vec3,
        range: f32,
        angle: f32,
    },
    Rectangle {
        axis_u: Vec3,
        axis_v: Vec3,
        direction: Vec3,
        range: f32,
    },
    Box {
        rotation: Quat,
        size: Vec3,
        blend: f32,
    },
    View {
        direction: Vec3,
    },
    Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub id: InstanceId,
    pub icon: &'static str,
    pub position: Vec3,
    pub shape: MarkerShape,
}

pub fn markers(world: &World) -> Vec<Marker> {
    let arena = world.instances();
    let world_root = world.world_root_id();
    let current_camera = arena.find_first_child_of_class(world_root, ClassId::Camera, false);
    let mut found = Vec::new();
    for node in arena.iter() {
        let relevant = matches!(
            node.component,
            InstanceComponent::Light(_)
                | InstanceComponent::Camera(_)
                | InstanceComponent::Sound(_)
                | InstanceComponent::Particle(_)
        );
        if !relevant || !arena.is_descendant_of(node.id, world_root) {
            continue;
        }
        let marker = match &node.component {
            InstanceComponent::Light(light) => {
                let Some((position, rotation, size)) = anchor(world, node.parent) else {
                    continue;
                };
                let direction = rotation * face_direction(light.face);
                match node.class {
                    ClassId::PointLight => Some(Marker {
                        id: node.id,
                        icon: "light",
                        position,
                        shape: MarkerShape::Sphere { range: light.range },
                    }),
                    ClassId::SpotLight => Some(Marker {
                        id: node.id,
                        icon: "spot-light",
                        position,
                        shape: MarkerShape::Cone {
                            direction,
                            range: light.range,
                            angle: light.angle,
                        },
                    }),
                    ClassId::AreaLight => {
                        let (u, v) = crate::render::face_tangents(rotation, light.face);
                        Some(Marker {
                            id: node.id,
                            icon: "panel-light",
                            position,
                            shape: MarkerShape::Rectangle {
                                axis_u: u * (light.width * 0.5),
                                axis_v: v * (light.height * 0.5),
                                direction,
                                range: light.range,
                            },
                        })
                    }
                    _ => Some(Marker {
                        id: node.id,
                        icon: "panel-light",
                        position: position + direction * face_depth(size, light.face),
                        shape: MarkerShape::Cone {
                            direction,
                            range: light.range,
                            angle: light.angle,
                        },
                    }),
                }
            }
            InstanceComponent::Camera(camera) if Some(node.id) != current_camera => Some(Marker {
                id: node.id,
                icon: "camera",
                position: camera.position,
                shape: MarkerShape::View {
                    direction: camera.rotation * -Vec3::Z,
                },
            }),
            InstanceComponent::Sound(sound) => {
                anchor(world, node.parent).map(|(position, _, _)| Marker {
                    id: node.id,
                    icon: "audio",
                    position,
                    shape: MarkerShape::Sphere {
                        range: sound.max_distance,
                    },
                })
            }
            InstanceComponent::Particle(_) => {
                anchor(world, node.parent).map(|(position, _, _)| Marker {
                    id: node.id,
                    icon: "sparkle",
                    position,
                    shape: MarkerShape::Point,
                })
            }
            _ => None,
        };
        if let Some(marker) = marker
            && marker.position.is_finite()
        {
            found.push(marker);
        }
    }
    for kind in COMPONENT_MARKERS {
        for &id in arena.builtin_ids(kind).iter() {
            if let Some(marker) = component_marker(world, id, kind)
                && marker.position.is_finite()
            {
                found.push(marker);
            }
        }
    }
    found
}

const COMPONENT_MARKERS: [ComponentKind; 6] = [
    ComponentKind::ParticleAttractor,
    ComponentKind::Volume,
    ComponentKind::FogVolume,
    ComponentKind::ReflectionProbe,
    ComponentKind::LightProbeVolume,
    ComponentKind::DecalProjector,
];

fn component_marker(world: &World, id: InstanceId, kind: ComponentKind) -> Option<Marker> {
    let object = world.world_object(id)?;
    let region = world.instances().region(id)?;
    let boxed = |blend: f32| MarkerShape::Box {
        rotation: region.rotation,
        size: region.size,
        blend: blend.max(0.0),
    };
    let (icon, shape) = match kind {
        ComponentKind::ParticleAttractor => {
            let attractor = object.particle_attractor()?;
            let shape = if attractor.shape == 1 {
                boxed(0.0)
            } else {
                MarkerShape::Sphere {
                    range: attractor.radius,
                }
            };
            ("sparkle", shape)
        }
        ComponentKind::Volume => ("volume", boxed(object.volume()?.blend_distance)),
        ComponentKind::FogVolume => ("fog", boxed(0.0)),
        ComponentKind::ReflectionProbe => {
            ("probe", boxed(object.reflection_probe()?.blend_distance))
        }
        ComponentKind::LightProbeVolume => (
            "probe-grid",
            boxed(object.light_probe_volume()?.blend_distance),
        ),
        ComponentKind::DecalProjector => ("decal", boxed(0.0)),
        _ => return None,
    };
    Some(Marker {
        id,
        icon,
        position: region.position,
        shape,
    })
}

fn anchor(world: &World, parent: Option<InstanceId>) -> Option<(Vec3, Quat, Vec3)> {
    let parent = parent?;
    let object = world.object(parent)?;
    let pose = world.world_pose(parent)?;
    Some((pose.position, pose.rotation, object.size()))
}

fn face_direction(face: u8) -> Vec3 {
    match face {
        0 => Vec3::X,
        1 => Vec3::Y,
        2 => Vec3::Z,
        3 => -Vec3::X,
        4 => -Vec3::Y,
        _ => -Vec3::Z,
    }
}

fn face_depth(size: Vec3, face: u8) -> f32 {
    match face {
        0 | 3 => size.x * 0.5,
        1 | 4 => size.y * 0.5,
        _ => size.z * 0.5,
    }
}

const CIRCLE_SEGMENTS: usize = 48;

fn circle(centre: Vec3, u: Vec3, v: Vec3, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    let point = |index: usize| {
        let angle = index as f32 / CIRCLE_SEGMENTS as f32 * std::f32::consts::TAU;
        centre + u * angle.cos() + v * angle.sin()
    };
    for index in 0..CIRCLE_SEGMENTS {
        overlay::segment(point(index), point(index + 1), colour, out);
    }
}

fn perpendiculars(direction: Vec3) -> (Vec3, Vec3) {
    let helper = if direction.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let u = direction.cross(helper).normalize_or(Vec3::X);
    (u, direction.cross(u).normalize_or(Vec3::Z))
}

pub fn extent_lines(marker: &Marker, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    let at = marker.position;
    match marker.shape {
        MarkerShape::Sphere { range } => {
            if range <= 0.0 || !range.is_finite() {
                return;
            }
            circle(at, Vec3::X * range, Vec3::Y * range, colour, out);
            circle(at, Vec3::X * range, Vec3::Z * range, colour, out);
            circle(at, Vec3::Y * range, Vec3::Z * range, colour, out);
        }
        MarkerShape::Cone {
            direction,
            range,
            angle,
        } => {
            if range <= 0.0 || !range.is_finite() {
                return;
            }
            let direction = direction.normalize_or(Vec3::NEG_Y);
            let half = (angle.clamp(0.0, 180.0) * 0.5).to_radians();
            let (u, v) = perpendiculars(direction);
            let centre = at + direction * (range * half.cos());
            let radius = range * half.sin();
            circle(centre, u * radius, v * radius, colour, out);
            for side in [u, -u, v, -v] {
                overlay::segment(at, centre + side * radius, colour, out);
            }
        }
        MarkerShape::Rectangle {
            axis_u,
            axis_v,
            direction,
            range,
        } => {
            let corners = [
                at + axis_u + axis_v,
                at - axis_u + axis_v,
                at - axis_u - axis_v,
                at + axis_u - axis_v,
            ];
            for index in 0..4 {
                overlay::segment(corners[index], corners[(index + 1) % 4], colour, out);
            }
            if range > 0.0 && range.is_finite() {
                overlay::segment(
                    at,
                    at + direction.normalize_or(Vec3::NEG_Y) * range,
                    colour,
                    out,
                );
            }
        }
        MarkerShape::Box {
            rotation,
            size,
            blend,
        } => {
            overlay::box_edges(at, rotation, size, colour, out);
            if blend > 0.0 {
                let faint = [colour[0], colour[1], colour[2], colour[3] * 0.35];
                overlay::box_edges(at, rotation, size + Vec3::splat(blend * 2.0), faint, out);
            }
        }
        MarkerShape::View { direction } => {
            let direction = direction.normalize_or(Vec3::NEG_Z);
            let (u, v) = perpendiculars(direction);
            let centre = at + direction * 4.0;
            let corners = [
                centre + u * 2.4 + v * 1.35,
                centre - u * 2.4 + v * 1.35,
                centre - u * 2.4 - v * 1.35,
                centre + u * 2.4 - v * 1.35,
            ];
            for index in 0..4 {
                overlay::segment(at, corners[index], colour, out);
                overlay::segment(corners[index], corners[(index + 1) % 4], colour, out);
            }
        }
        MarkerShape::Point => {}
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::WorldRef;
    use asterune_game_core::scripting::ScriptHost;

    use super::*;

    fn world_from(source: &str) -> WorldRef {
        let world = WorldRef::new(World::new());
        let host = ScriptHost::new(world.clone(), "Markers").expect("a host");
        host.run(source, "markers").expect("the scene builds");
        world
    }

    #[test]
    fn bodiless_instances_show_markers() {
        let world = world_from(
            r#"
            local lamp = Object.block()
            lamp:RemoveComponent(RigidBody)
            lamp.Position = Vector3.new(0, 10, 0)
            lamp.Parent = world
            local point = Instance.new("PointLight")
            point.Range = 12
            point.Parent = lamp
            local spot = Instance.new("SpotLight")
            spot.Parent = lamp
            Instance.new("Sound", lamp)
            Instance.new("ParticleEmitter", lamp)
            Object.decalProjector({ Position = Vector3.new(5, 0, 5), Parent = world })
            Object.fogVolume({ Parent = world })
            Object.reflectionProbe({ Parent = world })
            Object.volume({ Position = Vector3.new(0, 4, 0), Parent = world })
            local cutscene = Instance.new("Camera")
            cutscene.Transform = Transform.new(0, 3, 9)
            cutscene.Parent = world
            Instance.new("PointLight", game:GetService("Shared"))
            "#,
        );
        let found = markers(&world.borrow());
        let icons: Vec<&str> = found.iter().map(|marker| marker.icon).collect();
        for icon in [
            "light",
            "spot-light",
            "audio",
            "sparkle",
            "decal",
            "fog",
            "probe",
            "volume",
            "camera",
        ] {
            assert!(icons.contains(&icon), "a {icon} marker in {icons:?}");
        }
        assert_eq!(icons.iter().filter(|icon| **icon == "light").count(), 1);
        assert_eq!(
            icons.iter().filter(|icon| **icon == "camera").count(),
            1,
            "{icons:?}"
        );
        let point = found.iter().find(|marker| marker.icon == "light").unwrap();
        assert_eq!(point.position, Vec3::new(0.0, 10.0, 0.0));
        assert_eq!(point.shape, MarkerShape::Sphere { range: 12.0 });
        let decal = found.iter().find(|marker| marker.icon == "decal").unwrap();
        assert_eq!(decal.position, Vec3::new(5.0, 0.0, 5.0));
        let camera = found.iter().find(|marker| marker.icon == "camera").unwrap();
        assert_eq!(camera.position, Vec3::new(0.0, 3.0, 9.0));
        let volume = found.iter().find(|marker| marker.icon == "volume").unwrap();
        assert_eq!(volume.position, Vec3::new(0.0, 4.0, 0.0));
        assert_eq!(
            volume.shape,
            MarkerShape::Box {
                rotation: Quat::IDENTITY,
                size: Vec3::new(16.0, 8.0, 16.0),
                blend: 2.0,
            }
        );
    }

    #[test]
    fn light_and_projector_reach_drawn_as_lines() {
        let lamp = Marker {
            id: 1,
            icon: "light",
            position: Vec3::ZERO,
            shape: MarkerShape::Sphere { range: 8.0 },
        };
        let mut lines = Vec::new();
        extent_lines(&lamp, [1.0; 4], &mut lines);
        assert!(!lines.is_empty());
        let farthest = lines
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position).length())
            .fold(0.0, f32::max);
        assert!(
            (farthest - 8.0).abs() < 1e-3,
            "the circles are the range: {farthest}"
        );

        let point = Marker {
            shape: MarkerShape::Point,
            ..lamp
        };
        let mut none = Vec::new();
        extent_lines(&point, [1.0; 4], &mut none);
        assert!(none.is_empty(), "a sound has no reach to draw");
    }
}
