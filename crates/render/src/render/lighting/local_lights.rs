use asterune_runtime::baked_lighting::ScenarioWeights;
use asterune_runtime::instance::InstanceId;
use asterune_runtime::world::World;

use crate::color::srgb_to_linear;
use crate::render::effects;
use crate::render::lighting::light_tree::{GpuLocalLight, MAX_LOCAL_LIGHTS};

fn authored_light_color(value: [f32; 3]) -> glam::Vec3 {
    glam::Vec3::from_array(value).clamp(glam::Vec3::ZERO, glam::Vec3::ONE)
}

pub(crate) fn local_light_color(value: [f32; 3], realistic_lighting: bool) -> glam::Vec3 {
    let authored = authored_light_color(value);
    if realistic_lighting {
        srgb_to_linear(authored)
    } else {
        authored
    }
}

struct LightAnchor {
    position: glam::Vec3,
    rotation: glam::Quat,
    size: glam::Vec3,
}

fn light_anchor(world: &World, parent: InstanceId) -> Option<LightAnchor> {
    let object = world.world_object(parent)?;
    let pose = world.world_pose(parent)?;
    Some(LightAnchor {
        position: pose.position,
        rotation: pose.rotation,
        size: object.size(),
    })
}

pub(crate) fn scenario_lights(world: &World, name: &str) -> Vec<(glam::Vec3, f32)> {
    use asterune_runtime::instance::InstanceComponent;
    world
        .visual_effects()
        .filter_map(|node| {
            let InstanceComponent::Light(light) = &node.component else {
                return None;
            };
            if !light.enabled || light.brightness <= 0.0 || light.range <= 0.0 {
                return None;
            }
            world
                .lighting_scenario_of(node.id)
                .and_then(|id| world.node(id))
                .is_some_and(|scenario| scenario.name == name)
                .then_some(())?;
            let anchor = light_anchor(world, node.parent?)?;
            Some((anchor.position, light.range))
        })
        .collect()
}

pub(crate) fn scenario_light_reaches(
    lights: &[(glam::Vec3, f32)],
    center: glam::Vec3,
    radius: f32,
) -> bool {
    lights
        .iter()
        .any(|(position, range)| position.distance(center) <= radius + range)
}

pub fn face_tangents(rotation: glam::Quat, face: u8) -> (glam::Vec3, glam::Vec3) {
    use glam::Vec3;
    match face {
        0 | 3 => (rotation * Vec3::Z, rotation * Vec3::Y),
        1 | 4 => (rotation * Vec3::X, rotation * Vec3::Z),
        _ => (rotation * Vec3::X, rotation * Vec3::Y),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LightView {
    pub eye: glam::Vec3,
    pub forward: glam::Vec3,
}

fn local_light_importance(light: effects::LocalLight, view: LightView) -> f32 {
    let energy = light.color.element_sum() / 3.0 * light.brightness.max(0.0);
    let reach = light.range.max(0.1);
    let offset = light.position - view.eye;
    let covered = (reach * reach / offset.length_squared().max(reach * reach)).min(1.0);
    let behind = offset.dot(view.forward) < -reach;
    energy.max(0.0) * covered * if behind { 0.01 } else { 1.0 }
}

fn keep_within_budget(
    active: &mut Vec<(effects::LocalLight, f32)>,
    view: LightView,
    budget: usize,
) {
    if active.len() <= budget {
        return;
    }
    let mut ranked: Vec<(f32, (effects::LocalLight, f32))> = active
        .drain(..)
        .map(|entry| (local_light_importance(entry.0, view), entry))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let cutoff = ranked[budget].0;
    ranked.truncate(budget);
    for (importance, (light, _)) in &mut ranked {
        if cutoff > 0.0 {
            let t = ((*importance / cutoff - 1.0) / 1.5).clamp(0.0, 1.0);
            light.brightness *= t * t * (3.0 - 2.0 * t);
        }
    }
    active.extend(ranked.into_iter().map(|(_, entry)| entry));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LightTextureKind {
    Cookie,
    Profile,
}

pub fn collect_local_lights(
    world: &World,
    realistic_lighting: bool,
    view: LightView,
    budget: usize,
    scenarios: &ScenarioWeights,
    mut texture: impl FnMut(LightTextureKind, &str) -> Option<u32>,
) -> Vec<(effects::LocalLight, f32)> {
    use asterune_runtime::instance::{ClassId, InstanceComponent};
    use effects::{LightKind, LocalLight};
    use glam::Vec3;

    let mut active = Vec::new();
    for node in world.visual_effects() {
        let InstanceComponent::Light(value) = &node.component else {
            continue;
        };
        if !value.enabled
            || value.brightness <= 0.0
            || value.range <= 0.0
            || !value.brightness.is_finite()
            || !value.range.is_finite()
        {
            continue;
        }
        let scenario_weight = if scenarios.is_empty() {
            1.0
        } else {
            world
                .lighting_scenario_of(node.id)
                .and_then(|id| world.node(id))
                .map_or(1.0, |scenario| scenarios.get(&scenario.name))
        };
        if scenario_weight <= 0.0 {
            continue;
        }
        let Some(anchor) = node.parent.and_then(|id| light_anchor(world, id)) else {
            continue;
        };
        let local_direction = match value.face {
            0 => Vec3::X,
            1 => Vec3::Y,
            2 => Vec3::Z,
            3 => -Vec3::X,
            4 => -Vec3::Y,
            _ => -Vec3::Z,
        };
        let direction = anchor.rotation * local_direction;
        let kind = match node.class {
            ClassId::PointLight => LightKind::Point,
            ClassId::SpotLight => LightKind::Spot {
                direction,
                angle: value.angle,
            },
            ClassId::AreaLight => {
                let (axis_u, axis_v) = face_tangents(anchor.rotation, value.face);
                LightKind::Area {
                    direction,
                    axis_u: axis_u * (value.width * 0.5),
                    axis_v: axis_v * (value.height * 0.5),
                    two_sided: value.two_sided,
                }
            }
            _ => {
                let half = anchor.size * 0.5;
                let (axis_u, axis_v) = face_tangents(anchor.rotation, value.face);
                let (extent_u, extent_v) = match value.face {
                    0 | 3 => (half.z, half.y),
                    1 | 4 => (half.x, half.z),
                    _ => (half.x, half.y),
                };
                LightKind::Surface {
                    direction,
                    angle: value.angle,
                    axis_u: axis_u * extent_u,
                    axis_v: axis_v * extent_v,
                }
            }
        };
        let half = anchor.size * 0.5;
        let face_extent = match value.face {
            0 | 3 => half.x,
            1 | 4 => half.y,
            _ => half.z,
        };
        let position = match kind {
            LightKind::Spot { direction, .. } | LightKind::Surface { direction, .. } => {
                anchor.position + direction * face_extent
            }
            LightKind::Area { .. } | LightKind::Point => anchor.position,
        };
        let cookie = texture(LightTextureKind::Cookie, &value.texture);
        let profile = texture(LightTextureKind::Profile, &value.ies_profile);
        let far = value.range.max(0.056);
        active.push((
            LocalLight {
                facing: direction,
                reference: face_tangents(anchor.rotation, value.face).0,
                textures: cookie.map_or(0, |layer| layer + 1)
                    + 32 * profile.map_or(0, |layer| layer + 1),
                kind,
                position,
                color: local_light_color(value.color, realistic_lighting)
                    * Vec3::from_array(value.temperature_tint()),
                brightness: value.brightness * scenario_weight,
                range: value.range,
                shadows: value.shadows,
                source_radius: value.source_radius.clamp(0.0, 64.0),
                layers: effects::LightLayers::from_wire(value.render_layer),
                volumetric: if value.volumetric {
                    value.volumetric_intensity.clamp(0.0, 64.0)
                } else {
                    0.0
                },
                contact_shadows: value.contact_shadows,
            },
            (anchor.size.length() * 0.5 + 0.014).clamp(0.014, far - 0.014),
        ));
    }
    keep_within_budget(&mut active, view, budget);
    active
}

pub struct PackedLocalLights {
    pub uniforms: Vec<GpuLocalLight>,
    pub point_shadow_casters: Vec<effects::PointShadowLight>,
    pub projected_shadow_casters: Vec<effects::ProjectedShadowLight>,
    pub shadow_matrices: [[[f32; 4]; 4]; effects::MAX_PROJECTED_SHADOW_LAYERS],
    pub shadowed: usize,
}

pub fn pack_local_lights(
    lights: &[(effects::LocalLight, f32)],
    focus: glam::Vec3,
    shadows: bool,
) -> PackedLocalLights {
    use effects::{LightKind, projected_shadow_views, select_local_shadow_casters};
    let lights = &lights[..lights.len().min(MAX_LOCAL_LIGHTS)];
    let active: Vec<_> = lights.iter().map(|(light, _)| *light).collect();
    let near: Vec<_> = lights.iter().map(|(_, near)| *near).collect();
    let mut uniforms = vec![GpuLocalLight::default(); active.len()];
    let selected = if shadows {
        select_local_shadow_casters(&active, focus)
    } else {
        Vec::new()
    };
    let mut point_shadow_casters = Vec::new();
    let mut projected_shadow_casters = Vec::new();
    let mut shadow_slots = vec![0.0_f32; active.len()];
    let mut shadow_layer_counts = vec![0.0_f32; active.len()];
    let mut shadow_matrices =
        [glam::Mat4::IDENTITY.to_cols_array_2d(); effects::MAX_PROJECTED_SHADOW_LAYERS];
    for caster in &selected {
        match caster.light.kind {
            LightKind::Point => {
                point_shadow_casters.push(effects::PointShadowLight {
                    position: caster.light.position,
                    range: caster.light.range,
                    near: near[caster.source_index],
                    layers: caster.light.layers,
                });
                shadow_slots[caster.source_index] = point_shadow_casters.len() as f32;
            }
            _ => {
                let available = effects::MAX_PROJECTED_SHADOW_LAYERS
                    .saturating_sub(projected_shadow_casters.len());
                if available == 0 {
                    continue;
                }
                let matrices = projected_shadow_views(caster.light);
                if matrices.is_empty() || matrices.len() > available {
                    continue;
                }
                let count = matrices.len();
                let slot = projected_shadow_casters.len();
                for matrix in matrices {
                    shadow_matrices[projected_shadow_casters.len()] = matrix.to_cols_array_2d();
                    projected_shadow_casters.push(effects::ProjectedShadowLight {
                        view: matrix,
                        position: caster.light.position,
                        range: caster.light.range,
                        layers: caster.light.layers,
                    });
                }
                shadow_slots[caster.source_index] = -(slot as f32 + 1.0);
                shadow_layer_counts[caster.source_index] = count as f32;
            }
        }
    }
    for (index, light) in active.iter().enumerate() {
        let (kind, direction, cosine, surface_axis_u, surface_v_extent, shadow_extra) =
            match light.kind {
                LightKind::Point => (0.0, light.facing, -1.0, light.reference, 0.0, near[index]),
                LightKind::Spot { direction, angle } => (
                    1.0,
                    direction,
                    (angle.to_radians() * 0.5).cos(),
                    light.reference,
                    0.0,
                    shadow_layer_counts[index],
                ),
                LightKind::Surface {
                    direction,
                    angle,
                    axis_u,
                    axis_v,
                } => (
                    2.0,
                    direction,
                    (angle.to_radians() * 0.5).cos(),
                    axis_u,
                    axis_v.length(),
                    shadow_layer_counts[index],
                ),
                LightKind::Area {
                    direction,
                    axis_u,
                    axis_v,
                    two_sided,
                } => (
                    if two_sided { 4.0 } else { 3.0 },
                    direction,
                    0.0,
                    axis_u,
                    axis_v.length(),
                    shadow_layer_counts[index],
                ),
            };
        let depth_scale = if shadow_slots[index] < 0.0 {
            effects::projected_depth_scale(light.range)
        } else {
            0.0
        };
        uniforms[index].axis = surface_axis_u.extend(depth_scale).to_array();
        uniforms[index].data = [
            light.position.extend(kind).to_array(),
            light.color.extend(light.brightness).to_array(),
            direction.extend(cosine).to_array(),
            [
                light.range,
                shadow_slots[index],
                surface_v_extent,
                shadow_extra,
            ],
        ];
        uniforms[index].extra = [
            light
                .source_radius
                .max(effects::strip_source(light.kind).unwrap_or(0.0))
                .clamp(0.0, 64.0),
            (light.layers.mask() | if light.contact_shadows { 4 } else { 0 }) as f32,
            light.volumetric,
            light.textures as f32,
        ];
    }
    PackedLocalLights {
        uniforms,
        point_shadow_casters,
        projected_shadow_casters,
        shadow_matrices,
        shadowed: selected.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_light_width_matches_builder_axis() {
        use glam::{Quat, Vec3};
        let same = Quat::IDENTITY;
        for face in [1, 4] {
            assert_eq!(face_tangents(same, face), (Vec3::X, Vec3::Z));
        }
        for face in [0, 3] {
            assert_eq!(face_tangents(same, face), (Vec3::Z, Vec3::Y));
        }
        for face in [2, 5] {
            assert_eq!(face_tangents(same, face), (Vec3::X, Vec3::Y));
        }
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let (width, _) = face_tangents(turn, 4);
        assert!((width - turn * Vec3::X).length() < 1e-6);
    }

    #[test]
    fn local_shadow_slots_require_drawn_shadow_maps() {
        let lights: Vec<_> = [
            effects::LightKind::Point,
            effects::LightKind::Spot {
                direction: glam::Vec3::NEG_Z,
                angle: 60.0,
            },
        ]
        .into_iter()
        .map(|kind| {
            (
                effects::LocalLight {
                    kind,
                    shadows: true,
                    range: 20.0,
                    brightness: 1.0,
                    color: glam::Vec3::ONE,
                    ..Default::default()
                },
                0.1,
            )
        })
        .collect();
        let shadowed = pack_local_lights(&lights, glam::Vec3::ZERO, true);
        assert!(
            shadowed
                .uniforms
                .iter()
                .all(|light| light.data[3][1] != 0.0)
        );
        let unshadowed = pack_local_lights(&lights, glam::Vec3::ZERO, false);
        assert_eq!(unshadowed.uniforms.len(), lights.len());
        assert!(
            unshadowed
                .uniforms
                .iter()
                .all(|light| light.data[3][1] == 0.0)
        );
        assert!(unshadowed.point_shadow_casters.is_empty());
        assert!(unshadowed.projected_shadow_casters.is_empty());
        assert_eq!(unshadowed.shadowed, 0);
    }

    #[test]
    fn imported_lights_keep_colour_origin_and_area_after_save() {
        use asterune_mesh_import::{ImportedLight, LightKind, SourceFormat};
        use asterune_models::model_import;
        use asterune_runtime::datamodel::{DataModel, RuntimeContext};
        use glam::{Mat4, Quat, Vec3};

        let mut scene = asterune_mesh_import::read_bytes(
            b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
            SourceFormat::Obj,
            None,
            "Lights",
        )
        .unwrap();
        scene.up = asterune_mesh_import::UpAxis::Y;
        let turn = Quat::from_rotation_y(0.7);
        scene.nodes[0].transform =
            Mat4::from_scale_rotation_translation(Vec3::splat(2.0), turn, Vec3::new(2.0, 4.0, 6.0));
        for kind in [
            LightKind::Spot {
                inner: 15.0,
                outer: 60.0,
            },
            LightKind::Area {
                width: 2.0,
                height: 4.0,
            },
        ] {
            scene.lights.push(ImportedLight {
                name: "Lamp".into(),
                node: 0,
                kind,
                color: [1.0, 0.25, 0.04],
                intensity: 1.0,
                range: Some(10.0),
                shadows: true,
                direction: Vec3::NEG_Z,
            });
        }
        let plan = asterune_mesh_import::plan::plan(&scene, &Default::default()).unwrap();
        let mut model = DataModel::new(RuntimeContext::Studio);
        let world_root = model.find_service("World").unwrap();
        let offset = Vec3::new(20.0, 5.0, -10.0);
        model_import::graft_plan(
            &mut model.instances,
            &plan,
            world_root,
            asterune_runtime::instance::object::Pose::at(offset),
        )
        .unwrap();
        let saved = asterune_runtime::serialize::save_astx(&model.instances).unwrap();
        let loaded = asterune_runtime::serialize::load_astx(&saved).unwrap();
        let world = World::from_instance_arena(RuntimeContext::Studio, loaded).unwrap();
        let view = LightView {
            eye: Vec3::ZERO,
            forward: Vec3::NEG_Z,
        };
        let lamps = collect_local_lights(
            &world,
            true,
            view,
            16,
            &ScenarioWeights::default(),
            |_, _| None,
        );
        assert_eq!(lamps.len(), 2);
        for (light, _) in &lamps {
            assert!((light.color - Vec3::new(1.0, 0.25, 0.04)).length() < 1e-5);
            assert!((light.position - plan.lights[0].position - offset).length() < 1e-4);
            assert!((light.range - 10.0).abs() < 1e-4);
            match light.kind {
                effects::LightKind::Spot { direction, angle } => {
                    assert!((direction - turn * Vec3::NEG_Z).length() < 1e-5);
                    assert_eq!(angle, 60.0);
                }
                effects::LightKind::Area { axis_u, axis_v, .. } => {
                    assert!((axis_u.length() - 2.0).abs() < 1e-4);
                    assert!((axis_v.length() - 4.0).abs() < 1e-4);
                }
                _ => panic!("unexpected light"),
            }
        }
    }

    #[test]
    fn light_budget_prioritizes_visible_lights_and_fades_edges() {
        use glam::Vec3;
        let lamp = |z: f32| {
            (
                effects::LocalLight {
                    kind: effects::LightKind::Point,
                    position: Vec3::new(0.0, 2.0, z),
                    range: 8.0,
                    brightness: 1.0,
                    color: Vec3::ONE,
                    ..Default::default()
                },
                0.1,
            )
        };
        let view = LightView {
            eye: Vec3::ZERO,
            forward: Vec3::NEG_Z,
        };
        let mut lights: Vec<_> = (1..=10)
            .rev()
            .map(|step| lamp(-12.0 * step as f32))
            .collect();
        lights.push(lamp(20.0));
        keep_within_budget(&mut lights, view, 4);
        let kept: Vec<f32> = lights.iter().map(|(light, _)| light.position.z).collect();
        assert_eq!(
            kept,
            vec![-12.0, -24.0, -36.0, -48.0],
            "nearest ahead, none behind"
        );
        assert!(
            lights[0].0.brightness > 0.99,
            "well inside the budget: untouched"
        );
        assert!(
            lights[3].0.brightness < 0.5,
            "the last kept is faded toward the first dropped: {}",
            lights[3].0.brightness
        );
    }

    #[test]
    fn local_light_color_legacy_vs_future() {
        let value = [1.0, 174.0 / 255.0, 92.0 / 255.0];
        let legacy = local_light_color(value, false);
        let future = local_light_color(value, true);
        assert_eq!(legacy, glam::Vec3::from_array(value));
        assert_eq!(future, srgb_to_linear(legacy));
        assert!(future.y < legacy.y && future.z < legacy.z);
        assert_eq!(future.x, 1.0);
    }
}
