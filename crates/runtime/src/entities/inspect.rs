use asterune_entities::glam::{EulerRot, Quat, Vec3};
use asterune_entities::{Entity, FieldKind};
use serde::Serialize;

use super::builtin::Transform;
use super::host::Entities;
use super::meshes::{MeshAsset, MeshSource};
use crate::instance::InstanceId;
use crate::instance::object::Shape as Primitive;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityInspection {
    pub index: u32,
    pub generation: u32,
    /// The instance that owns it (a Foliage, an Object with a spawner, a script's
    /// container), when it is one.
    pub owner: Option<InstanceId>,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: f32,
    /// The box its mesh is drawn in, in the world: what an editor outlines.
    pub bounds: Option<EntityBounds>,
    pub components: Vec<InspectedComponent>,
    /// A Foliage's placement: which one, so an editor can change it.
    pub foliage: Option<FoliagePlacementRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityBounds {
    pub centre: [f32; 3],
    pub rotation: [f32; 4],
    pub size: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedComponent {
    pub name: String,
    /// One of the engine's (`Entity.Transform`), not a place's own.
    pub builtin: bool,
    pub fields: Vec<InspectedField>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedField {
    pub name: String,
    /// The value as text: `1.25, 0, -3.5` for a vector, `35°, 0°, 0°` for a
    /// turn, a variant's name, `#RRGGBB` for a colour.
    pub text: String,
    /// A colour field's colour (sRGB, 0-1), for a swatch.
    pub color: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoliagePlacementRef {
    pub id: InstanceId,
    /// Its cell (`FoliageCell`) and row there: where the placement is saved.
    pub cell: [i32; 2],
    pub row: u32,
    pub kind: u32,
}

struct Shape {
    ball: bool,
    half: Vec3,
    offset: Vec3,
    turn: Quat,
}

fn shapes_of(asset: &MeshAsset) -> Vec<Shape> {
    match &asset.source {
        MeshSource::Parts(parts) => parts
            .iter()
            .map(|p| Shape {
                ball: p.shape == Primitive::Ball,
                half: p.size * 0.5,
                offset: p.offset,
                turn: p.rotation,
            })
            .collect(),
        MeshSource::Shape(shape) => vec![Shape {
            ball: *shape == Primitive::Ball,
            half: asset.size * 0.5,
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        }],
        MeshSource::Asset(_) => vec![Shape {
            ball: false,
            half: asset.size * 0.5,
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        }],
    }
}

fn enter(origin: Vec3, direction: Vec3, half: Vec3, ball: bool) -> Option<f32> {
    let half = half.max(Vec3::splat(1e-4));
    if ball {
        let (o, d) = (origin / half, direction / half);
        let a = d.dot(d);
        let b = o.dot(d);
        let c = o.dot(o) - 1.0;
        let disc = b * b - a * c;
        if disc < 0.0 || a <= 0.0 {
            return None;
        }
        let root = disc.sqrt();
        let near = (-b - root) / a;
        let far = (-b + root) / a;
        return if far < 0.0 { None } else { Some(near.max(0.0)) };
    }
    let mut low = f32::NEG_INFINITY;
    let mut high = f32::INFINITY;
    for axis in 0..3 {
        let (o, d, h) = (origin[axis], direction[axis], half[axis]);
        if d.abs() < 1e-12 {
            if o.abs() > h {
                return None;
            }
            continue;
        }
        let (a, b) = ((-h - o) / d, (h - o) / d);
        low = low.max(a.min(b));
        high = high.min(a.max(b));
        if low > high {
            return None;
        }
    }
    if high < 0.0 { None } else { Some(low.max(0.0)) }
}

fn local_box(shapes: &[Shape]) -> (Vec3, Vec3) {
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = Vec3::splat(f32::NEG_INFINITY);
    for shape in shapes {
        let axes = [
            shape.turn * Vec3::X * shape.half.x,
            shape.turn * Vec3::Y * shape.half.y,
            shape.turn * Vec3::Z * shape.half.z,
        ];
        let reach = axes[0].abs() + axes[1].abs() + axes[2].abs();
        low = low.min(shape.offset - reach);
        high = high.max(shape.offset + reach);
    }
    if !low.is_finite() || !high.is_finite() {
        return (Vec3::ZERO, Vec3::ONE);
    }
    ((low + high) * 0.5, high - low)
}

fn trim(value: f32, places: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let text = format!("{value:.places$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    if text == "-0" { "0".to_owned() } else { text }
}

fn srgb(linear: f32) -> f32 {
    let c = linear.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

impl Entities {
    pub fn pick(
        &self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
        eye: Vec3,
    ) -> Option<(Entity, f32)> {
        let ids = self.ids();
        let world = self.world();
        if world.is_empty() || world.registry().len() <= ids.mesh.0 as usize {
            return None;
        }
        let fields = self.fields();
        let meshes = self.meshes();
        let mut cache: Vec<Option<(Vec<Shape>, f32)>> = Vec::new();
        cache.resize_with(meshes.len() + 1, || None);
        let mut best: Option<(Entity, f32)> = None;
        let mut query = world.read_query(&[ids.transform, ids.mesh], &[ids.lod_range]);
        query.for_each_chunk_ref(world, |chunk| {
            let positions = chunk.read(fields.position);
            let rotations = chunk.read(fields.rotation);
            let scales = chunk.read(fields.scale);
            let assets = chunk.read(fields.mesh_asset);
            let culls = chunk.try_read(fields.cull_distance);
            let entities = chunk.entities();
            for i in 0..chunk.len() {
                let handle = assets[i];
                let Some(asset) = meshes.get(handle) else {
                    continue;
                };
                let slot = &mut cache[handle as usize];
                if slot.is_none() {
                    *slot = Some((shapes_of(asset), asset.radius()));
                }
                let (shapes, radius) = slot.as_ref().expect("filled above");
                let (p, s) = (positions[i], scales[i].max(1e-4));
                let seen = eye.distance(p);
                let cull = culls.map_or(0.0, |c| c[i]);
                if (asset.cull_distance > 0.0 && seen > asset.cull_distance)
                    || (cull > 0.0 && seen > cull)
                {
                    continue;
                }
                let r = radius * s;
                let to = p - origin;
                let along = to.dot(direction);
                if along < -r || along - r > reach {
                    continue;
                }
                if to.length_squared() - along * along > r * r {
                    continue;
                }
                if best.is_some_and(|(_, d)| along - r > d) {
                    continue;
                }
                let turn = rotations[i].inverse();
                let lo = turn * (origin - p) / s;
                let ld = turn * direction / s;
                for shape in shapes {
                    let back = shape.turn.inverse();
                    let so = back * (lo - shape.offset);
                    let sd = back * ld;
                    if let Some(t) = enter(so, sd, shape.half, shape.ball)
                        && t <= reach
                        && best.is_none_or(|(_, d)| t < d)
                    {
                        best = Some((entities[i], t));
                    }
                }
            }
        });
        best
    }

    pub fn inspect(&self, entity: Entity) -> Option<EntityInspection> {
        let world = self.world();
        let components = world.components_of(entity)?.to_vec();
        let transform = world
            .get::<Transform>(entity)
            .unwrap_or(Transform::IDENTITY);
        let registry = world.registry();
        let mut inspected = Vec::with_capacity(components.len());
        let mut bytes = [0u8; 64];
        for &component in &components {
            let info = registry.info(component);
            let mut fields = Vec::with_capacity(info.fields.len());
            for (index, field) in info.fields.iter().enumerate() {
                let size = field.kind.size();
                if size > bytes.len()
                    || !world.read_field_raw(entity, component, index as u16, &mut bytes[..size])
                {
                    continue;
                }
                let raw = &bytes[..size];
                let f32_at = |at: usize| f32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
                let u32_at = |at: usize| u32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
                let mut color = None;
                let text = match field.kind {
                    FieldKind::F32 => trim(f32_at(0), 3),
                    FieldKind::I32 => (u32_at(0) as i32).to_string(),
                    FieldKind::U32 => u32_at(0).to_string(),
                    FieldKind::U16 => u16::from_le_bytes([raw[0], raw[1]]).to_string(),
                    FieldKind::U8 => raw[0].to_string(),
                    FieldKind::Bool => (raw[0] != 0).to_string(),
                    FieldKind::Enum => {
                        let value = u32_at(0);
                        field
                            .variants
                            .get(value as usize)
                            .cloned()
                            .unwrap_or_else(|| value.to_string())
                    }
                    FieldKind::Vec2 => format!("{}, {}", trim(f32_at(0), 2), trim(f32_at(4), 2)),
                    FieldKind::Vec3 => format!(
                        "{}, {}, {}",
                        trim(f32_at(0), 2),
                        trim(f32_at(4), 2),
                        trim(f32_at(8), 2)
                    ),
                    FieldKind::Quat => {
                        let q = Quat::from_xyzw(f32_at(0), f32_at(4), f32_at(8), f32_at(12));
                        let (y, x, z) = q.normalize().to_euler(EulerRot::YXZ);
                        format!(
                            "{}°, {}°, {}°",
                            trim(x.to_degrees(), 1),
                            trim(y.to_degrees(), 1),
                            trim(z.to_degrees(), 1)
                        )
                    }
                    FieldKind::Color => {
                        let c = [srgb(f32_at(0)), srgb(f32_at(4)), srgb(f32_at(8))];
                        color = Some(c);
                        let byte = |v: f32| (v * 255.0).round() as u8;
                        format!("#{:02X}{:02X}{:02X}", byte(c[0]), byte(c[1]), byte(c[2]))
                    }
                    FieldKind::Entity => {
                        let other = Entity {
                            index: u32_at(0),
                            generation: u32_at(4),
                        };
                        if other.is_null() {
                            "none".to_owned()
                        } else {
                            format!("#{}·{}", other.index, other.generation)
                        }
                    }
                    FieldKind::Raw { size, .. } => format!("{size} bytes"),
                };
                fields.push(InspectedField {
                    name: field.name.clone(),
                    text,
                    color,
                });
            }
            inspected.push(InspectedComponent {
                name: info.name.clone(),
                builtin: (component.0 as usize) < super::BUILTIN_NAMES.len(),
                fields,
            });
        }
        let owner = world.owner_of(entity).and_then(|o| self.instance_of(o));
        let bounds = world
            .get::<super::Mesh>(entity)
            .and_then(|mesh| self.meshes().get(mesh.asset))
            .map(|asset| {
                let (centre, size) = local_box(&shapes_of(asset));
                let s = transform.scale;
                EntityBounds {
                    centre: (transform.position + transform.rotation * (centre * s)).to_array(),
                    rotation: transform.rotation.to_array(),
                    size: (size * s).to_array(),
                }
            });
        let foliage = match (owner, world.get::<super::SavedRow>(entity)) {
            (Some(id), Some(saved)) => {
                self.foliage_cell_at(id, saved.cell)
                    .map(|cell| FoliagePlacementRef {
                        id,
                        cell: [cell.x, cell.z],
                        row: saved.row,
                        kind: world
                            .get::<super::Promotable>(entity)
                            .map(|p| p.template)
                            .or_else(|| {
                                let mesh = world.get::<super::Mesh>(entity)?;
                                self.foliage_kind_of(id, mesh.asset)
                            })
                            .unwrap_or(0),
                    })
            }
            _ => None,
        };
        Some(EntityInspection {
            index: entity.index,
            generation: entity.generation,
            owner,
            position: transform.position.to_array(),
            rotation: transform.rotation.to_array(),
            scale: transform.scale,
            bounds,
            components: inspected,
            foliage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_match_box_and_sphere_surfaces() {
        let t = enter(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, Vec3::splat(0.5), false).unwrap();
        assert!((t - 4.5).abs() < 1e-5, "{t}");
        assert!(enter(Vec3::new(0.6, 0.6, -5.0), Vec3::Z, Vec3::splat(0.5), false).is_none());
        assert!(enter(Vec3::new(0.45, 0.45, -5.0), Vec3::Z, Vec3::splat(0.5), true).is_none());
        let t = enter(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, Vec3::splat(0.5), true).unwrap();
        assert!((t - 4.5).abs() < 1e-5, "{t}");
        assert_eq!(enter(Vec3::ZERO, Vec3::X, Vec3::ONE, false), Some(0.0));
        assert!(enter(Vec3::new(0.0, 0.0, 5.0), Vec3::Z, Vec3::splat(0.5), false).is_none());
    }

    #[test]
    fn numbers_read_short() {
        assert_eq!(trim(1.250, 2), "1.25");
        assert_eq!(trim(3.0, 2), "3");
        assert_eq!(trim(-0.0001, 2), "0");
        assert_eq!(trim(12.3456, 3), "12.346");
    }
}
