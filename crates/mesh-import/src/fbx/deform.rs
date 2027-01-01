use std::collections::HashMap;

use anyhow::Result;
use glam::{DMat4, DVec3};

use super::document::{Document, Object};
use super::tree::Prop;

pub(super) struct Skin {
    pub name: String,
    pub joints: Vec<Joint>,
    pub rows: HashMap<u32, Vec<(u16, f32)>>,
}

pub(super) struct Joint {
    pub model: i64,
    pub inverse_bind: DMat4,
    pub bind: DMat4,
}

pub(super) struct Shape {
    pub name: String,
    pub weight: f32,
    pub deltas: HashMap<u32, DVec3>,
}

fn matrix(cluster: &Object<'_, '_>, name: &str) -> Result<Option<DMat4>> {
    let values = cluster.node.array_f64(name)?;
    Ok(<[f64; 16]>::try_from(values)
        .ok()
        .map(|values| DMat4::from_cols_array(&values))
        .filter(|matrix| matrix.is_finite() && matrix.determinant().abs() > 1e-30))
}

fn deformers<'p, 'd, 'a>(
    document: &'p Document<'d, 'a>,
    of: i64,
    kind: &'static str,
) -> impl Iterator<Item = &'p Object<'d, 'a>> {
    document
        .children_of(of)
        .map(|(_, child)| child)
        .filter(move |child| child.class == "Deformer" && child.kind == kind)
}

pub(super) fn skin(document: &Document<'_, '_>, geometry: i64) -> Result<Option<Skin>> {
    let mut name = "";
    let mut joints = Vec::new();
    let mut rows: HashMap<u32, Vec<(u16, f32)>> = HashMap::new();
    for deformer in deformers(document, geometry, "Skin") {
        name = if name.is_empty() { deformer.name } else { name };
        for cluster in deformers(document, deformer.id, "Cluster") {
            let bone = document
                .children_of(cluster.id)
                .map(|(_, child)| child)
                .find(|child| child.class == "Model");
            let (Some(bone), Some(inverse_bind), Some(bind), Ok(slot)) = (
                bone,
                matrix(cluster, "Transform")?,
                matrix(cluster, "TransformLink")?,
                u16::try_from(joints.len()),
            ) else {
                continue;
            };
            joints.push(Joint {
                model: bone.id,
                inverse_bind,
                bind,
            });
            let points = cluster.node.array_i64("Indexes")?;
            let weights = cluster.node.array_f64("Weights")?;
            for (point, weight) in points.into_iter().zip(weights) {
                if let Ok(point) = u32::try_from(point)
                    && weight > 0.0
                {
                    rows.entry(point).or_default().push((slot, weight as f32));
                }
            }
        }
    }
    for row in rows.values_mut() {
        row.sort_by(|left, right| right.1.total_cmp(&left.1));
    }
    Ok((!joints.is_empty()).then(|| Skin {
        name: name.to_owned(),
        joints,
        rows,
    }))
}

pub(super) fn shapes(document: &Document<'_, '_>, geometry: i64) -> Result<Vec<Shape>> {
    let mut shapes = Vec::new();
    for deformer in deformers(document, geometry, "BlendShape") {
        for channel in deformers(document, deformer.id, "BlendShapeChannel") {
            let Some(shape) = document
                .children_of(channel.id)
                .map(|(_, child)| child)
                .filter(|child| child.class == "Geometry" && child.kind == "Shape")
                .last()
            else {
                continue;
            };
            let points = shape.node.array_i64("Indexes")?;
            let moved = shape.node.array_f64("Vertices")?;
            let percent = document
                .properties(channel)
                .f64("DeformPercent")
                .or_else(|| channel.node.value("DeformPercent").and_then(Prop::as_f64))
                .unwrap_or(0.0);
            shapes.push(Shape {
                name: channel.name.to_owned(),
                weight: (percent / 100.0) as f32,
                deltas: points
                    .into_iter()
                    .zip(moved.as_chunks::<3>().0)
                    .filter_map(|(point, delta)| {
                        Some((u32::try_from(point).ok()?, DVec3::from_array(*delta)))
                    })
                    .collect(),
            });
        }
    }
    Ok(shapes)
}
