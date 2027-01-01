use std::collections::BTreeMap;

use glam::{Mat3, Mat4, Vec3};

use crate::scene::{ImportedScene, ImportedSkin, Primitive};

pub type Row = Vec<(usize, f32)>;

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub node: usize,
    pub parent: Option<usize>,
    pub rest: Mat4,
}

pub fn bones(scene: &ImportedScene) -> Vec<Bone> {
    let world: BTreeMap<usize, Mat4> = scene.flatten().into_iter().collect();
    let mut rest_of: BTreeMap<usize, Mat4> = BTreeMap::new();
    let mut claimed: Vec<usize> = Vec::new();
    for skin in &scene.skins {
        let placed = topmost(scene, skin)
            .and_then(|slot| Some(*world.get(skin.joints.get(slot)?)? * inverse_bind(skin, slot)))
            .unwrap_or(Mat4::IDENTITY);
        for (slot, node) in skin.joints.iter().enumerate() {
            if *node >= scene.nodes.len() || rest_of.contains_key(node) {
                continue;
            }
            let bind = inverse_bind(skin, slot);
            let rest = if bind == Mat4::IDENTITY {
                world.get(node).copied().unwrap_or(Mat4::IDENTITY)
            } else {
                placed * bind.inverse()
            };
            rest_of.insert(*node, rest);
            claimed.push(*node);
        }
    }
    if claimed.is_empty() {
        return Vec::new();
    }

    let parents = scene.parents();

    let is_bone = |node: usize| rest_of.contains_key(&node);
    let bone_parent = |mut node: usize| -> Option<usize> {
        for _ in 0..scene.nodes.len() {
            let parent = parents.get(node).copied().flatten()?;
            if is_bone(parent) {
                return Some(parent);
            }
            node = parent;
        }
        None
    };

    let mut ordered: Vec<usize> = Vec::with_capacity(claimed.len());
    let mut seen: BTreeMap<usize, bool> = claimed.iter().map(|node| (*node, false)).collect();
    let children_of = |node: usize| -> Vec<usize> {
        claimed
            .iter()
            .copied()
            .filter(|candidate| bone_parent(*candidate) == Some(node))
            .collect()
    };
    let mut stack: Vec<usize> = claimed
        .iter()
        .copied()
        .filter(|node| bone_parent(*node).is_none())
        .rev()
        .collect();
    while let Some(node) = stack.pop() {
        if seen.insert(node, true) == Some(true) {
            continue;
        }
        ordered.push(node);
        let mut children = children_of(node);
        children.reverse();
        stack.extend(children);
    }
    for node in &claimed {
        if seen.get(node) != Some(&true) {
            ordered.push(*node);
        }
    }

    let slot_of: BTreeMap<usize, usize> = ordered
        .iter()
        .enumerate()
        .map(|(slot, node)| (*node, slot))
        .collect();
    ordered
        .into_iter()
        .map(|node| Bone {
            name: bone_name(scene, node),
            node,
            parent: bone_parent(node).and_then(|parent| slot_of.get(&parent).copied()),
            rest: rest_of.get(&node).copied().unwrap_or(Mat4::IDENTITY),
        })
        .collect()
}

fn inverse_bind(skin: &ImportedSkin, slot: usize) -> Mat4 {
    skin.inverse_bind
        .get(slot)
        .copied()
        .filter(|matrix| matrix.is_finite() && matrix.determinant().abs() > 1.0e-30)
        .unwrap_or(Mat4::IDENTITY)
}

fn topmost(scene: &ImportedScene, skin: &ImportedSkin) -> Option<usize> {
    let parents = scene.parents();
    skin.joints.iter().position(|node| {
        let mut at = parents.get(*node).copied().flatten();
        for _ in 0..scene.nodes.len() {
            match at {
                Some(above) if skin.joints.contains(&above) => return false,
                Some(above) => at = parents.get(above).copied().flatten(),
                None => break,
            }
        }
        true
    })
}

pub struct Posed {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub rows: Vec<Row>,
    pub morphs: Vec<Vec<Vec3>>,
    pub mirrored: bool,
}

pub fn posed(
    scene: &ImportedScene,
    skin: &ImportedSkin,
    primitive: &Primitive,
    bones: &[Bone],
) -> Posed {
    let bone_of: BTreeMap<usize, usize> = bones
        .iter()
        .enumerate()
        .map(|(slot, bone)| (bone.node, slot))
        .collect();
    let joints: Vec<Option<(usize, Mat4)>> = skin
        .joints
        .iter()
        .enumerate()
        .map(|(slot, node)| {
            let bone = *bone_of.get(node)?;
            Some((bone, bones[bone].rest * inverse_bind(skin, slot)))
        })
        .collect();
    let whole = topmost(scene, skin)
        .and_then(|slot| joints.get(slot).copied().flatten())
        .map_or(Mat4::IDENTITY, |(_, matrix)| matrix);

    let weighted = primitive.joints.len() == primitive.positions.len()
        && primitive.weights.len() == primitive.positions.len();
    let mut positions = Vec::with_capacity(primitive.positions.len());
    let mut normals = Vec::with_capacity(primitive.normals.len());
    let mut rows: Vec<Row> = Vec::new();
    let mut morphs = vec![Vec::with_capacity(primitive.positions.len()); primitive.morphs.len()];
    for (index, position) in primitive.positions.iter().enumerate() {
        let mut row = Row::new();
        let mut matrix = Mat4::ZERO;
        let mut total = 0.0;
        if weighted {
            for (joint, weight) in primitive.joints[index].iter().zip(primitive.weights[index]) {
                let Some((bone, placed)) = joints.get(usize::from(*joint)).copied().flatten()
                else {
                    continue;
                };
                if !weight.is_finite() || weight <= 0.0 {
                    continue;
                }
                match row.iter_mut().find(|(held, _)| *held == bone) {
                    Some((_, held)) => *held += weight,
                    None => row.push((bone, weight)),
                }
                matrix += placed * weight;
                total += weight;
            }
        }
        let matrix = if total > 0.0 {
            matrix * (1.0 / total)
        } else {
            whole
        };
        for (_, weight) in &mut row {
            *weight /= total;
        }
        positions.push(matrix.transform_point3(*position));
        if let Some(normal) = primitive.normals.get(index) {
            let turn = Mat3::from_mat4(matrix);
            let turned = if turn.determinant().abs() > 1.0e-30 {
                turn.inverse().transpose() * *normal
            } else {
                *normal
            };
            normals.push(turned.normalize_or(Vec3::Y));
        }
        for (moved, morph) in morphs.iter_mut().zip(&primitive.morphs) {
            let delta = morph.deltas.get(index).copied().unwrap_or(Vec3::ZERO);
            moved.push(matrix.transform_vector3(delta));
        }
        rows.push(row);
    }
    if rows.iter().all(Row::is_empty) {
        rows.clear();
    }
    Posed {
        positions,
        normals,
        rows,
        morphs,
        mirrored: whole.determinant() < 0.0,
    }
}

/// Whether two vertices follow the same bones closely enough to be one.
/// Lips and fingers that touch at rest do not, and must come apart.
pub fn follow_alike(left: &Row, right: &Row) -> bool {
    const APART: f32 = 0.05;
    let of = |row: &Row, bone: usize| {
        row.iter()
            .find(|(held, _)| *held == bone)
            .map_or(0.0, |(_, weight)| *weight)
    };
    let gained: f32 = left
        .iter()
        .map(|(bone, weight)| (weight - of(right, *bone)).abs())
        .sum();
    let lost: f32 = right
        .iter()
        .filter(|(bone, _)| !left.iter().any(|(held, _)| held == bone))
        .map(|(_, weight)| weight)
        .sum();
    gained + lost <= APART
}

fn bone_name(scene: &ImportedScene, node: usize) -> String {
    let name = scene
        .nodes
        .get(node)
        .map(|node| node.name.trim())
        .unwrap_or_default();
    if name.is_empty() || name == "Node" {
        format!("Bone{node}")
    } else {
        name.to_owned()
    }
}
