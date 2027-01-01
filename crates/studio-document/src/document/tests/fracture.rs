use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::geometry::sized_mesh;
use asterune_game_core::instance::object::{ColliderSource, Fidelity, Recipe};
use asterune_game_core::reflection::Variant;
use glam::{Affine3A, Vec3};

use crate::StudioDocument;
use crate::document::fracture::{pieces_of, points_of};

fn block(document: &mut StudioDocument) -> InstanceId {
    let id = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(id, "Geometry.Size", Variant::Vector3([4.0, 2.0, 1.0]))
        .unwrap();
    document
        .set_reflected_property(id, "Position", Variant::Vector3([5.0, 1.0, 0.0]))
        .unwrap();
    document
        .set_reflected_property(id, "Rotation", Variant::Vector3([0.0, 90.0, 0.0]))
        .unwrap();
    id
}

fn set(document: &mut StudioDocument, id: InstanceId, field: &str, value: Variant) {
    document
        .set_reflected_property(id, &format!("Destructible.{field}"), value)
        .unwrap();
}

fn volume(document: &StudioDocument, id: InstanceId) -> f32 {
    let arena = document.arena();
    let mut total = 0.0;
    for part in std::iter::once(id).chain(arena.children(id)) {
        let Some(mut mesh) = arena
            .object(part)
            .and_then(|object| object.geometry.as_ref())
            .and_then(sized_mesh)
        else {
            continue;
        };
        let pose = arena.world_pose(part).unwrap();
        mesh.transform(Affine3A::from_rotation_translation(
            pose.rotation,
            pose.position,
        ));
        total += mesh.volume();
    }
    total
}

#[test]
fn fracture_inserts_all_pieces_in_single_undo_step() {
    let mut document = StudioDocument::blank();
    let id = block(&mut document);
    document.add_components(&[id], "Destructible").unwrap();
    set(&mut document, id, "Pieces", Variant::Float(8.0));
    let pieces = document.fracture(id, None).unwrap();
    assert_eq!(pieces.len(), 8, "eight seeds in a box: eight cells");
    assert_eq!(pieces_of(&document, id), pieces);
    let total: f32 = pieces.iter().map(|&piece| volume(&document, piece)).sum();
    assert!(
        (total - 8.0).abs() < 0.08,
        "the pieces fill the 8 m³ block: {total}"
    );
    let arena = document.arena();
    let root = arena.object(id).unwrap();
    assert!(
        !root.renderable.as_ref().unwrap().visible,
        "the whole is hidden"
    );
    assert!(
        !root.collider.as_ref().unwrap().enabled,
        "and does not collide"
    );
    for &piece in &pieces {
        let object = arena.object(piece).unwrap();
        assert!(object.body.is_none(), "welded until it breaks");
        let collider = object.collider.as_ref().unwrap();
        assert_eq!(
            collider.source,
            ColliderSource::FromGeometry {
                fidelity: Fidelity::Hull
            }
        );
        let at = arena.world_pose(piece).unwrap().position;
        assert!(
            (at.x - 5.0).abs() <= 0.5 && (at.z).abs() <= 2.0 && (at.y - 1.0).abs() <= 1.0,
            "{at}"
        );
    }
    let inside: Vec<InstanceId> = pieces
        .iter()
        .flat_map(|&piece| arena.children(piece))
        .filter(|&child| arena.get(child).is_some_and(|node| node.name == "Inside"))
        .collect();
    assert_eq!(inside.len(), 8, "every piece has cut faces");
    let look = arena
        .object(inside[0])
        .unwrap()
        .renderable
        .as_ref()
        .unwrap();
    let [r, g, b] = asterune_game_core::instance::object::Destructible::default().inside_color;
    assert_eq!(look.color, [r, g, b, 1.0], "drawn with the inside colour");

    assert_eq!(document.undo_label(), Some("Fracture Block"));
    document.undo().unwrap();
    assert!(
        pieces_of(&document, id).is_empty(),
        "one step takes the pieces away"
    );
    assert!(
        document
            .arena()
            .object(id)
            .unwrap()
            .renderable
            .as_ref()
            .unwrap()
            .visible
    );
}

#[test]
fn repeated_fracture_replaces_pieces() {
    let mut document = StudioDocument::blank();
    let id = block(&mut document);
    let first = document.fracture(id, None).unwrap();
    set(
        &mut document,
        id,
        "Pattern",
        Variant::Enum(asterune_game_core::reflection::EnumValue {
            enum_name: "FracturePattern",
            value: 2,
        }),
    );
    set(&mut document, id, "Pieces", Variant::Float(3.0));
    let second = document.fracture(id, None).unwrap();
    assert_eq!(second.len(), 3, "three slices");
    assert!(
        first
            .iter()
            .all(|&piece| document.arena().get(piece).is_none()),
        "the old pieces are gone"
    );
    assert!(
        (second
            .iter()
            .map(|&piece| volume(&document, piece))
            .sum::<f32>()
            - 8.0)
            .abs()
            < 0.08
    );
}

#[test]
fn point_pattern_creates_piece_per_seed() {
    let mut document = StudioDocument::blank();
    let id = block(&mut document);
    document.add_components(&[id], "Destructible").unwrap();
    set(
        &mut document,
        id,
        "Pattern",
        Variant::Enum(asterune_game_core::reflection::EnumValue {
            enum_name: "FracturePattern",
            value: 3,
        }),
    );
    assert!(document.fracture(id, None).is_err(), "no points yet");
    let near = document
        .add_fracture_point(id, Some(Vec3::new(5.0, 1.0, -1.5)), true)
        .unwrap();
    let far = document
        .add_fracture_point(id, Some(Vec3::new(5.0, 1.0, 1.5)), true)
        .unwrap();
    assert_eq!(points_of(&document, id), vec![near, far]);
    let pieces = document.fracture(id, None).unwrap();
    assert_eq!(pieces.len(), 2);
    let mut sides: Vec<f32> = pieces
        .iter()
        .map(|&piece| document.arena().world_pose(piece).unwrap().position.z)
        .collect();
    sides.sort_by(f32::total_cmp);
    assert!(
        (sides[0] + 1.0).abs() < 0.05 && (sides[1] - 1.0).abs() < 0.05,
        "split halfway between: {sides:?}"
    );
    assert_eq!(points_of(&document, id).len(), 2, "the points stay");
}

#[test]
fn removing_fracture_restores_object() {
    let mut document = StudioDocument::blank();
    let id = block(&mut document);
    document.fracture(id, None).unwrap();
    document.remove_fracture(id).unwrap();
    let object = document.arena().object(id).unwrap();
    assert!(object.destructible().is_none());
    assert!(
        object.renderable.as_ref().unwrap().visible && object.collider.as_ref().unwrap().enabled
    );
    assert!(pieces_of(&document, id).is_empty());
    assert!(document.remove_fracture(id).is_err(), "nothing to remove");
}
