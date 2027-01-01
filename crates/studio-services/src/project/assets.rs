use asterune_core_types::enums;
use asterune_game_core::instance::object::Shape;
use asterune_game_core::scene::SceneTemplate;

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewPart {
    pub shape: &'static str,
    pub size: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub color: [f32; 3],
    pub transparency: f32,
    pub material: String,
    pub material_asset: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub parts: Vec<PreviewPart>,
    pub total: usize,
}

pub const PREVIEW_LIMIT: usize = 96;

pub fn scene_preview(template: &SceneTemplate) -> Preview {
    preview_of(&template.arena, template.root)
}

pub fn preview_of(arena: &InstanceArena, root: InstanceId) -> Preview {
    struct Drawn<'a> {
        size: glam::Vec3,
        shape: Shape,
        look: &'a asterune_game_core::instance::object::Renderable,
    }
    let mut parts: Vec<(glam::Vec3, glam::Quat, Drawn)> = Vec::new();
    for id in std::iter::once(root).chain(arena.descendants(root)) {
        let Some(object) = arena.object(id) else {
            continue;
        };
        let (Some(geometry), Some(look), Some(pose)) =
            (&object.geometry, &object.renderable, arena.world_pose(id))
        else {
            continue;
        };
        parts.push((
            pose.position,
            pose.rotation,
            Drawn {
                size: geometry.size,
                shape: geometry.shape().unwrap_or(Shape::Block),
                look,
            },
        ));
    }
    let total = parts.len();
    if parts.is_empty() {
        return Preview::default();
    }
    let mut low = glam::Vec3::splat(f32::INFINITY);
    let mut high = glam::Vec3::splat(f32::NEG_INFINITY);
    for (position, rotation, part) in &parts {
        let matrix = glam::Mat3::from_quat(*rotation);
        let half = part.size * 0.5;
        let reach = glam::Vec3::new(
            matrix.x_axis.x.abs() * half.x
                + matrix.y_axis.x.abs() * half.y
                + matrix.z_axis.x.abs() * half.z,
            matrix.x_axis.y.abs() * half.x
                + matrix.y_axis.y.abs() * half.y
                + matrix.z_axis.y.abs() * half.z,
            matrix.x_axis.z.abs() * half.x
                + matrix.y_axis.z.abs() * half.y
                + matrix.z_axis.z.abs() * half.z,
        );
        low = low.min(*position - reach);
        high = high.max(*position + reach);
    }
    let centre = (low + high) * 0.5;

    parts.sort_by(|a, b| {
        let volume = |part: &Drawn| part.size.x * part.size.y * part.size.z;
        volume(&b.2)
            .partial_cmp(&volume(&a.2))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    parts.truncate(PREVIEW_LIMIT);

    let drawn = parts
        .into_iter()
        .map(|(position, rotation, part)| {
            let (x, y, z) = rotation.to_euler(glam::EulerRot::XYZ);
            let offset = position - centre;
            PreviewPart {
                shape: shape_name(part.shape),
                size: [part.size.x, part.size.y, part.size.z],
                position: [offset.x, offset.y, offset.z],
                rotation: [x, y, z],
                color: {
                    let [r, g, b, _] = part.look.color;
                    [r, g, b]
                },
                transparency: part.look.transparency,
                material: material_name(part.look.material),
                material_asset: part.look.material_asset().to_owned(),
            }
        })
        .collect();
    Preview {
        parts: drawn,
        total,
    }
}

fn shape_name(shape: Shape) -> &'static str {
    match shape {
        Shape::Ball => "Ball",
        Shape::Block => "Block",
        Shape::Cylinder => "Cylinder",
        Shape::Wedge => "Wedge",
        Shape::CornerWedge => "CornerWedge",
        Shape::Truss => "Truss",
        Shape::Prism => "Prism",
        Shape::Pyramid => "Pyramid",
        Shape::Ramp => "Ramp",
        Shape::InvertedRamp => "InvertedRamp",
    }
}

fn material_name(material: u8) -> String {
    enums::material_name(material).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::instance::object::Recipe;

    #[test]
    fn preview_centres_on_bounds_and_skips_undrawn() {
        let mut document = crate::StudioDocument::blank();
        let world = document.insert_destination(ClassId::Folder, None).unwrap();
        let kit = document
            .insert_instance(ClassId::Folder, Some(world))
            .unwrap();
        for offset in [200.0f32, 204.0] {
            let part = document.insert_object(Recipe::Block, Some(kit)).unwrap();
            document
                .transform(
                    crate::TransformProperty::Position,
                    &[(part, [offset, 0.0, 0.0])],
                )
                .unwrap();
        }
        document
            .insert_instance(ClassId::ModuleScript, Some(kit))
            .unwrap();
        let arena = document.arena().share();
        let shot = preview_of(&arena, kit);
        assert_eq!(shot.total, 2, "the script is not drawn");
        let mut xs: Vec<f32> = shot.parts.iter().map(|part| part.position[0]).collect();
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(xs, vec![-2.0, 2.0], "centred on itself, 4 apart");
    }

    #[test]
    fn code_only_preview_is_empty() {
        let mut document = crate::StudioDocument::blank();
        let world = document.insert_destination(ClassId::Folder, None).unwrap();
        let kit = document
            .insert_instance(ClassId::Folder, Some(world))
            .unwrap();
        document
            .insert_instance(ClassId::ModuleScript, Some(kit))
            .unwrap();
        let shot = preview_of(document.arena(), kit);
        assert_eq!(shot.total, 0);
        assert!(shot.parts.is_empty());
    }
}
