use glam::{Mat3, Mat4, Quat, Vec3};

use super::ImportOptions;
use crate::scene::{ImportedScene, LightKind};
use crate::texture::ImportedTexture;

#[derive(Clone, Debug)]
pub struct PlanLight {
    pub name: String,
    pub kind: PlanLightKind,
    pub position: Vec3,
    pub rotation: Quat,
    pub color: [f32; 3],
    pub brightness: f32,
    pub range: f32,
    pub shadows: bool,
    pub from_surface: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanLightKind {
    Point,
    Spot { angle: f32 },
    Area { width: f32, height: f32 },
}

#[derive(Clone, Debug)]
pub struct PlanCamera {
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    pub fov: f32,
}

#[derive(Clone, Debug)]
pub struct PlanSun {
    pub direction: Vec3,
    pub color: [f32; 3],
    pub shadows: bool,
}

#[derive(Clone, Debug)]
pub struct PlanEnvironment {
    pub texture: ImportedTexture,
    pub brightness: f32,
    pub rotation: f32,
}

const ENGINE_SKY_LEVEL: f32 = 0.6;
const TYPICAL_BRIGHTNESS: f32 = 3.0;
const RANGE_FLOOR: f32 = 0.015;
const MAX_SHADOWED: usize = 8;
const MAX_SURFACE_LIGHTS: usize = 160;
const SURFACE_BRIGHTNESS_PER_AREA: f32 = 40.0;
const SURFACE_RANGE_FLOOR: f32 = 0.02;

pub(super) struct Lighting {
    pub lights: Vec<PlanLight>,
    pub cameras: Vec<PlanCamera>,
    pub sun: Option<PlanSun>,
    pub environment: Option<PlanEnvironment>,
    pub warnings: Vec<String>,
}

fn range_for(brightness: f32) -> f32 {
    (brightness * 25.0 / RANGE_FLOOR).sqrt().clamp(12.0, 160.0) * 0.28
}

pub(super) fn plan(scene: &ImportedScene, options: &ImportOptions, to_world: Mat4) -> Lighting {
    let world = scene.world_transforms();
    let mut active = vec![false; scene.nodes.len()];
    for (node, _) in scene.flatten() {
        active[node] = true;
    }
    let active_light = |light: &&crate::scene::ImportedLight| {
        active.get(light.node).copied().unwrap_or(false)
            && light.intensity > 0.0
            && light.color.iter().any(|channel| *channel > 0.0)
    };
    let unit = to_world.x_axis.truncate().length();
    let placed = |node: usize| -> Mat4 { to_world * world.get(node).copied().unwrap_or_default() };
    let direction_of = |node: usize, local: Vec3| -> Vec3 {
        let matrix = placed(node);
        Mat3::from_mat4(matrix)
            .mul_vec3(local)
            .normalize_or(Vec3::NEG_Y)
    };
    let mut warnings = Vec::new();

    let mut sun = scene
        .lights
        .iter()
        .filter(active_light)
        .filter(|light| light.kind == LightKind::Directional)
        .max_by(|a, b| a.intensity.total_cmp(&b.intensity))
        .map(|light| PlanSun {
            direction: -direction_of(light.node, light.direction),
            color: light.color,
            shadows: light.shadows,
        });
    if options.environment != Some(false)
        && sun
            .as_ref()
            .is_some_and(|sun| sun.color.iter().any(|c| (*c - 1.0).abs() > 1e-3))
    {
        warnings.push("the directional light's colour is approximated by the engine's daylight colour; its direction and shadow setting are preserved".to_owned());
    }
    let directional = scene
        .lights
        .iter()
        .filter(active_light)
        .filter(|light| light.kind == LightKind::Directional)
        .count();
    if directional > 1 {
        warnings.push(format!(
            "{directional} directional lights: the strongest became the sun, the rest were left out"
        ));
    }

    let environment = scene
        .environment
        .as_ref()
        .filter(|environment| options.environment.unwrap_or(environment.explicit))
        .and_then(|environment| {
            let texture = match crate::dependency::read(&environment.path)
                .and_then(|bytes| ImportedTexture::read(bytes, file_name(&environment.path)))
            {
                Ok(texture) => texture,
                Err(error) => {
                    warnings.push(format!("the environment map was not imported: {error:#}"));
                    return None;
                }
            };
            // Positive source exposure is normalized to the engine's sky.
            // An explicitly disabled environment must remain dark.
            let brightness = if environment.intensity == 0.0 {
                0.0
            } else {
                (ENGINE_SKY_LEVEL / environment.sky_level).clamp(1e-4, 1e4)
            };
            if (environment.intensity - 1.0).abs() > 1e-3 && environment.intensity > 0.0 {
                warnings.push("the environment map's source exposure was recalibrated to the engine's sky brightness".to_owned());
            }
            let mut rotation = 0.0;
            match (&sun, environment.sun.filter(|_| brightness > 0.0)) {
                (Some(sun), Some(map_sun)) => {
                    let azimuth = |d: Vec3| d.x.atan2(-d.z).to_degrees();
                    if sun.direction.x.hypot(sun.direction.z) > 1e-3 {
                        rotation = azimuth(map_sun) - azimuth(sun.direction);
                    }
                    let elevation = |d: Vec3| d.y.clamp(-1.0, 1.0).asin().to_degrees();
                    let apart = (elevation(sun.direction) - elevation(map_sun)).abs();
                    if apart > 10.0 {
                        warnings.push(format!(
                            "the environment map's sun stands {:.0}° high and the scene's light \
                             {:.0}°; the map was turned to face the light, and shadows follow \
                             the light",
                            elevation(map_sun),
                            elevation(sun.direction)
                        ));
                    }
                }
                (None, Some(map_sun)) => {
                    sun = Some(PlanSun {
                        direction: map_sun,
                        color: [1.0; 3],
                        shadows: true,
                    });
                }
                _ => {}
            }
            Some(PlanEnvironment {
                texture,
                brightness,
                rotation: rotation.rem_euclid(360.0),
            })
        });

    let mut lights = Vec::new();
    if options.lights {
        let local: Vec<_> = scene
            .lights
            .iter()
            .filter(active_light)
            .filter(|light| light.kind != LightKind::Directional)
            .collect();
        let mut intensities: Vec<f32> = local.iter().map(|light| light.intensity).collect();
        if local
            .iter()
            .any(|light| matches!(light.kind, LightKind::Spot { inner, .. } if inner > 0.0))
        {
            warnings.push("spotlight inner cones use the engine's fixed falloff; outer cone angles are preserved".to_owned());
        }
        intensities.sort_by(f32::total_cmp);
        let typical = intensities
            .get(intensities.len() / 2)
            .copied()
            .unwrap_or(1.0)
            .max(1e-6);
        for light in local {
            let matrix = placed(light.node);
            let position = matrix.w_axis.truncate();
            let direction = direction_of(light.node, light.direction);
            let local_up = if light.direction.normalize_or(Vec3::NEG_Z).dot(Vec3::Y).abs() > 0.99 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            let up = direction_of(light.node, local_up);
            let brightness = (TYPICAL_BRIGHTNESS * (light.intensity / typical)).clamp(0.0, 40.0);
            let range = light
                .range
                .map(|range| range * unit)
                .unwrap_or_else(|| range_for(brightness))
                .clamp(0.003, 140.0);
            let kind = match light.kind {
                LightKind::Spot { outer, .. } => PlanLightKind::Spot {
                    angle: outer.clamp(1.0, 179.0),
                },
                LightKind::Area { width, height } => PlanLightKind::Area {
                    width: (width
                        * matrix
                            .transform_vector3(
                                light.direction.cross(local_up).normalize_or(Vec3::X),
                            )
                            .length())
                    .max(0.014),
                    height: (height * matrix.transform_vector3(local_up).length()).max(0.014),
                },
                _ => PlanLightKind::Point,
            };
            lights.push(PlanLight {
                name: light.name.clone(),
                kind,
                position,
                rotation: look_rotation(direction, up),
                color: light.color,
                brightness,
                range,
                shadows: light.shadows,
                from_surface: false,
            });
        }
    }
    // A sky offered beside an interior can contain a bright sun. Enabling
    // that background must not silently switch off the interior's lamps.
    // Use the file's own directional lights for the automatic lamp policy.
    let daylit = directional > 0;
    if options.emissive_lights.unwrap_or(!daylit) {
        let made = surface_lights(scene, &world, to_world, options);
        if made.capped {
            warnings.push(format!(
                "emissive surfaces were gathered into {} lights",
                made.lights.len()
            ));
        }
        lights.extend(made.lights);
    }
    let mut shadowed: Vec<usize> = (0..lights.len())
        .filter(|index| lights[*index].shadows)
        .collect();
    shadowed.sort_by(|a, b| lights[*b].brightness.total_cmp(&lights[*a].brightness));
    for index in shadowed.into_iter().skip(MAX_SHADOWED) {
        lights[index].shadows = false;
    }

    let cameras = if options.cameras {
        scene
            .cameras
            .iter()
            .filter(|camera| active.get(camera.node).copied().unwrap_or(false))
            .map(|camera| {
                let matrix = placed(camera.node);
                let forward = direction_of(camera.node, camera.forward);
                let up = direction_of(camera.node, camera.up);
                PlanCamera {
                    name: camera.name.clone(),
                    position: matrix.w_axis.truncate(),
                    rotation: look_rotation(forward, up),
                    fov: camera.fov,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    Lighting {
        lights,
        cameras,
        sun: sun.filter(|_| options.environment != Some(false)),
        environment,
        warnings,
    }
}

fn look_rotation(forward: Vec3, up: Vec3) -> Quat {
    let back = -forward.normalize_or(Vec3::NEG_Z);
    let right = up
        .cross(back)
        .try_normalize()
        .unwrap_or_else(|| back.any_orthonormal_vector());
    let up = back.cross(right);
    Quat::from_mat3(&Mat3::from_cols(right, up, back)).normalize()
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

struct SurfaceLights {
    lights: Vec<PlanLight>,
    capped: bool,
}

fn surface_lights(
    scene: &ImportedScene,
    world: &[Mat4],
    to_world: Mat4,
    options: &ImportOptions,
) -> SurfaceLights {
    let budget = options.max_surface_lights.unwrap_or(MAX_SURFACE_LIGHTS);
    if budget == 0 || options.emissive_light_scale == 0.0 {
        return SurfaceLights {
            lights: Vec::new(),
            capped: false,
        };
    }
    struct Emitter {
        position: Vec3,
        normal: Vec3,
        power: f32,
        color: Vec3,
    }
    let mut emitters = Vec::new();
    for (node, _) in scene.flatten() {
        let transform = world[node];
        let Some(mesh) = scene.nodes[node]
            .mesh
            .and_then(|mesh| scene.meshes.get(mesh))
        else {
            continue;
        };
        let matrix = to_world * transform;
        let orientation = matrix.determinant().signum();
        for primitive in &mesh.primitives {
            let Some(material) = primitive
                .material
                .and_then(|material| scene.materials.get(material))
            else {
                continue;
            };
            let Some(average) = material.emissive_average else {
                continue;
            };
            let colour = Vec3::from_array(average);
            let luminance = colour.dot(Vec3::new(0.2126, 0.7152, 0.0722));
            if luminance < 0.02 {
                continue;
            }
            for triangle in primitive.indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|index| {
                    matrix.transform_point3(
                        primitive
                            .positions
                            .get(index as usize)
                            .copied()
                            .unwrap_or_default(),
                    )
                });
                let cross = (b - a).cross(c - a);
                let area = cross.length() * 0.5;
                if area <= 0.0 {
                    continue;
                }
                emitters.push(Emitter {
                    position: (a + b + c) / 3.0,
                    normal: cross.normalize_or_zero() * orientation,
                    power: area * luminance,
                    color: colour / luminance.max(1e-6),
                });
            }
        }
    }
    if emitters.is_empty() {
        return SurfaceLights {
            lights: Vec::new(),
            capped: false,
        };
    }
    let mut cell = 1.2;
    let mut capped = false;
    loop {
        let mut cells: std::collections::HashMap<[i32; 3], (Vec3, Vec3, Vec3, f32)> =
            std::collections::HashMap::new();
        for emitter in &emitters {
            let key = (emitter.position / cell).floor().as_ivec3().to_array();
            let entry = cells
                .entry(key)
                .or_insert((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0.0));
            entry.0 += emitter.position * emitter.power;
            entry.1 += emitter.normal * emitter.power;
            entry.2 += emitter.color * emitter.power;
            entry.3 += emitter.power;
        }
        if cells.len() > budget && cell < 64.0 {
            cell *= 2.0;
            capped = true;
            continue;
        }
        let mut cells: Vec<_> = cells.into_iter().collect();
        cells.sort_by_key(|(key, _)| *key);
        if cells.len() > budget {
            cells.sort_by(|a, b| b.1.3.total_cmp(&a.1.3));
        }
        let mut lights: Vec<PlanLight> = cells
            .into_iter()
            .filter(|(_, (_, _, _, power))| *power > 0.0)
            .map(|(_, (position, normal, colour, power))| {
                let centre = position / power;
                let facing = normal / power;
                let out = if facing.length() > 0.3 {
                    facing.normalize() * 1.0
                } else {
                    Vec3::ZERO
                };
                let colour = (colour / power).max(Vec3::ZERO);
                let colour = colour / colour.max_element().max(1e-6);
                let colour = colour.lerp(Vec3::ONE, 0.45);
                let brightness =
                    (power * SURFACE_BRIGHTNESS_PER_AREA * options.emissive_light_scale)
                        .clamp(0.0, 4.0);
                PlanLight {
                    name: "EmissiveLight".to_owned(),
                    kind: PlanLightKind::Point,
                    position: centre + out,
                    rotation: Quat::IDENTITY,
                    color: (colour / colour.max_element().max(1e-6)).to_array(),
                    brightness,
                    range: (brightness * 25.0 / SURFACE_RANGE_FLOOR)
                        .sqrt()
                        .clamp(8.0, 80.0),
                    shadows: false,
                    from_surface: true,
                }
            })
            .collect();
        lights.retain(|light| light.brightness > 0.06);
        if lights.len() > budget {
            lights.truncate(budget);
            capped = true;
        }
        return SurfaceLights { lights, capped };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collinear_camera_axes_still_produce_valid_frame() {
        for forward in [Vec3::X, Vec3::Y, Vec3::NEG_Z] {
            let rotation = look_rotation(forward, forward);
            assert!(rotation.is_finite() && rotation.is_normalized());
            assert!((rotation * Vec3::NEG_Z - forward).length() < 1e-5);
            assert!((rotation * Vec3::Y).dot(forward).abs() < 1e-5);
        }
    }
}
