use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use asterune_game_core::instance::foliage_brush::{
    self, ArenaGround, FoliageBrush, FoliageBrushOp, StampResult,
};
use asterune_game_core::instance::{
    CellBlob, ClassId, FoliageCell, FoliageComponent, FoliagePlacement, FoliageShape, FoliageType,
    InstanceComponent, InstanceId, MAX_FOLIAGE_SHAPES, MAX_FOLIAGE_TYPES,
};
use glam::{Quat, Vec3};

use super::{Document, HistoryState};
use crate::text::{Policy, tr};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FoliagePatch {
    reference: usize,
    cells: Vec<(FoliageCell, Option<CellBlob>)>,
}

impl FoliagePatch {
    pub(crate) fn bytes(&self) -> usize {
        self.cells
            .iter()
            .map(|(_, blob)| blob.as_ref().map_or(0, |b| b.0.len()) + 16)
            .sum()
    }
}

pub(crate) struct FoliageStroke {
    label: String,
    id: InstanceId,
    base: Arc<BTreeMap<FoliageCell, CellBlob>>,
    ground: ArenaGround,
    stamps: u64,
}

impl<P: Policy> Document<P> {
    pub fn foliage_ids(&self) -> Vec<InstanceId> {
        self.arena
            .iter()
            .filter(|node| node.class == ClassId::Foliage && !node.destroyed)
            .map(|node| node.id)
            .collect()
    }

    pub fn foliage(&self, id: InstanceId) -> Option<&FoliageComponent> {
        match &self.arena.get(id)?.component {
            InstanceComponent::Foliage(foliage) => Some(foliage),
            _ => None,
        }
    }

    fn foliage_mut(&mut self, id: InstanceId) -> Result<&mut FoliageComponent> {
        if let Some(reason) = &self.locked {
            return Err(anyhow!("{reason}"));
        }
        if self.is_locked(id) {
            return Err(anyhow!("{}", tr!(P, "terrain.labels.foliage_locked")));
        }
        match self.arena.get_mut(id).map(|node| &mut node.component) {
            Some(InstanceComponent::Foliage(foliage)) => Ok(foliage),
            _ => Err(anyhow!("{}", tr!(P, "terrain.errors.not_foliage"))),
        }
    }

    fn archivable_reference(&self, id: InstanceId) -> Option<usize> {
        self.arena
            .iter()
            .filter(|node| node.archivable)
            .position(|node| node.id == id)
    }

    pub fn foliage_stroke_active(&self) -> bool {
        self.foliage_stroke.is_some()
    }

    pub fn begin_foliage_stroke(&mut self, id: InstanceId, label: &str) -> Result<()> {
        self.settle_preview()?;
        if self.foliage_stroke.is_some() {
            self.end_foliage_stroke()?;
        }
        let base = self.foliage_mut(id)?.cells.clone();
        let mut ground = ArenaGround::new(&self.arena);
        ground.floor = Some(0.0);
        self.foliage_stroke = Some(FoliageStroke {
            label: label.to_owned(),
            id,
            base,
            ground,
            stamps: 0,
        });
        Ok(())
    }

    pub fn foliage_stroke(
        &mut self,
        op: FoliageBrushOp,
        brush: FoliageBrush,
    ) -> Result<StampResult> {
        let Some(mut stroke) = self.foliage_stroke.take() else {
            return Err(anyhow!(
                "{}",
                tr!(P, "terrain.labels.no_foliage_stroke_progress")
            ));
        };
        stroke.stamps += 1;
        stroke.ground.centre_y = brush.centre.y;
        stroke.ground.reach = brush.radius * 2.0 + 64.0;
        let brush = FoliageBrush {
            seed: brush.seed ^ stroke.stamps.wrapping_mul(0x9E37_79B9_7F4A_7C15),
            ..brush
        };
        let result = self
            .foliage_mut(stroke.id)
            .map(|foliage| foliage_brush::stamp(foliage, op, &brush, &mut stroke.ground));
        self.foliage_stroke = Some(stroke);
        result
    }

    pub fn end_foliage_stroke(&mut self) -> Result<usize> {
        let Some(stroke) = self.foliage_stroke.take() else {
            return Ok(0);
        };
        let Some(foliage) = self.foliage(stroke.id) else {
            return Ok(0);
        };
        let (old, new) = (&stroke.base, &foliage.cells);
        let mut before = Vec::new();
        let mut after = Vec::new();
        let keys: std::collections::BTreeSet<FoliageCell> =
            old.keys().chain(new.keys()).copied().collect();
        for cell in keys {
            let (was, is) = (old.get(&cell), new.get(&cell));
            let same = match (was, is) {
                (Some(a), Some(b)) => Arc::ptr_eq(&a.0, &b.0) || a.0 == b.0,
                (None, None) => true,
                _ => false,
            };
            if !same {
                before.push((cell, was.cloned()));
                after.push((cell, is.cloned()));
            }
        }
        if after.is_empty() {
            return Ok(0);
        }
        let reference = self
            .archivable_reference(stroke.id)
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.messages.foliage_not_archivable")))?;
        let changed = after.len();
        self.snapshot = None;
        self.arena.drain_events();
        let mut changes =
            super::changes::ChangeSet::touched(&self.arena, &[stroke.id], &["FoliageCells"]);
        self.settle_changes(&mut changes, Default::default());
        self.record_edit(
            stroke.label,
            None,
            HistoryState::Foliage(Arc::new(FoliagePatch {
                reference,
                cells: before,
            })),
            HistoryState::Foliage(Arc::new(FoliagePatch {
                reference,
                cells: after,
            })),
            changes,
            Default::default(),
        );
        Ok(changed)
    }

    pub fn set_foliage_types(
        &mut self,
        id: InstanceId,
        types: Vec<FoliageType>,
        label: &str,
        coalesce: bool,
    ) -> Result<()> {
        self.foliage_mut(id)?;
        let mut types: Vec<FoliageType> = types.into_iter().map(FoliageType::sanitized).collect();
        types.truncate(MAX_FOLIAGE_TYPES);
        let mutate = move |arena: &mut asterune_game_core::instance::InstanceArena| -> Result<()> {
            let Some(InstanceComponent::Foliage(foliage)) =
                arena.get_mut(id).map(|node| &mut node.component)
            else {
                return Err(anyhow!("{}", tr!(P, "terrain.errors.not_foliage")));
            };
            if foliage.types == types {
                return Ok(());
            }
            if types.len() < foliage.types.len() {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "terrain.errors.foliage_types_only_grow")
                ));
            }
            foliage.types = types;
            foliage.revision = foliage.revision.wrapping_add(1);
            arena.notify_changed(id, "FoliageTypes");
            Ok(())
        };
        if coalesce {
            self.edit_coalesced_for(id, label, mutate)
        } else {
            self.edit(label, mutate)
        }
    }

    pub fn add_foliage_type(&mut self, id: InstanceId, kind: FoliageType) -> Result<usize> {
        let mut types = self.foliage_mut(id)?.types.clone();
        if types.len() >= MAX_FOLIAGE_TYPES {
            return Err(anyhow!("{}", tr!(P, "terrain.errors.foliage_types_full")));
        }
        types.push(kind);
        let index = types.len() - 1;
        self.set_foliage_types(
            id,
            types,
            &tr!(P, "terrain.actions.add_foliage_type"),
            false,
        )?;
        Ok(index)
    }

    pub fn remove_foliage_type(&mut self, id: InstanceId, index: usize) -> Result<usize> {
        let foliage = self.foliage_mut(id)?;
        if index >= foliage.types.len() {
            return Err(anyhow!("{}", tr!(P, "terrain.errors.no_such_foliage_type")));
        }
        if foliage.types.len() == 1 {
            return Err(anyhow!(
                "{}",
                tr!(P, "terrain.errors.foliage_keeps_one_type")
            ));
        }
        self.edit(
            tr!(P, "terrain.actions.delete_foliage_type"),
            move |arena| {
                let Some(InstanceComponent::Foliage(foliage)) =
                    arena.get_mut(id).map(|node| &mut node.component)
                else {
                    return Err(anyhow!("{}", tr!(P, "terrain.errors.not_foliage")));
                };
                let removed = foliage.remove_type(index);
                arena.notify_changed(id, "FoliageTypes");
                arena.notify_changed(id, "FoliageCells");
                Ok(removed)
            },
        )
    }

    pub fn edit_foliage_placement(
        &mut self,
        id: InstanceId,
        cell: FoliageCell,
        row: usize,
        label: &str,
        edit: impl FnOnce(FoliagePlacement) -> Option<FoliagePlacement>,
    ) -> Result<bool> {
        if self.foliage_mut(id)?.placement(cell, row).is_none() {
            return Ok(false);
        }
        self.begin_foliage_stroke(id, label)?;
        let edited = self
            .foliage_mut(id)
            .map(|f| f.edit_placement(cell, row, edit));
        self.end_foliage_stroke()?;
        edited
    }

    pub fn foliage_type_from_model(&self, model: InstanceId) -> Result<FoliageType> {
        let arena = &self.arena;
        let node = arena
            .get(model)
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.errors.foliage_object_gone")))?;
        let mut parts: Vec<(Vec3, Quat, Vec3, u8, [f32; 3])> = std::iter::once(model)
            .chain(arena.descendants(model))
            .filter_map(|id| {
                let object = arena.object(id)?;
                let geometry = object.geometry.as_ref()?;
                let look = object
                    .renderable
                    .as_ref()
                    .filter(|look| look.transparency < 0.999)?;
                let pose = arena.world_pose(id)?;
                Some((
                    pose.position,
                    pose.rotation,
                    geometry.size,
                    geometry
                        .shape()
                        .unwrap_or(asterune_game_core::instance::object::Shape::Block)
                        as u8,
                    [look.color[0], look.color[1], look.color[2]],
                ))
            })
            .collect();
        if parts.is_empty() {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "terrain.errors.foliage_object_no_shapes",
                    name = node.name
                )
            ));
        }
        parts.sort_by(|a, b| {
            let volume = |s: Vec3| s.x * s.y * s.z;
            volume(b.2).total_cmp(&volume(a.2))
        });
        parts.truncate(MAX_FOLIAGE_SHAPES);
        let (mut low, mut high) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for (position, rotation, size, _, _) in &parts {
            let half = *size * 0.5;
            let reach = (*rotation * Vec3::X * half.x).abs()
                + (*rotation * Vec3::Y * half.y).abs()
                + (*rotation * Vec3::Z * half.z).abs();
            low = low.min(*position - reach);
            high = high.max(*position + reach);
        }
        let origin = Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5);
        let height = (high.y - low.y).max(0.01);
        let mut kind = FoliageType {
            name: node.name.clone(),
            shapes: parts
                .iter()
                .map(|(position, rotation, size, shape, color)| {
                    let offset = *position - origin;
                    FoliageShape {
                        shape: *shape,
                        color: *color,
                        size: size.to_array(),
                        offset: offset.to_array(),
                        rotation: rotation.to_array(),
                        sways: offset.y > height * 0.4,
                    }
                })
                .collect(),
            template: asterune_game_core::instance::paths::instance_path(arena, self.root, model)
                .unwrap_or_default(),
            ..FoliageType::default()
        };
        let has_mesh = std::iter::once(model)
            .chain(arena.descendants(model))
            .any(|id| {
                arena
                    .object(id)
                    .and_then(|object| object.geometry.as_ref())
                    .is_some_and(|geometry| geometry.shape().is_none())
            });
        if has_mesh {
            kind.mesh = kind.template.clone();
        }
        if height > 4.0 {
            kind.impostor_distance = 160.0;
            kind.shadow_distance = 200.0;
            kind.density = 1.0;
            kind.wind = 0.04;
        }
        if let Some((_, rotation, size, _, _)) =
            parts.iter().find(|(position, rotation, size, _, _)| {
                let up = (*rotation * Vec3::Y * size.y)
                    .abs()
                    .y
                    .max((*rotation * Vec3::X * size.x).abs().y)
                    .max((*rotation * Vec3::Z * size.z).abs().y);
                position.y - up * 0.5 <= low.y + 0.05 && up > height * 0.25
            })
        {
            let across = [
                (*rotation * Vec3::X * size.x),
                (*rotation * Vec3::Y * size.y),
                (*rotation * Vec3::Z * size.z),
            ];
            let mut flat: Vec<f32> = across
                .iter()
                .filter(|v| v.y.abs() < v.length() * 0.5)
                .map(|v| v.length())
                .collect();
            flat.sort_by(f32::total_cmp);
            let width = flat.first().copied().unwrap_or(0.0);
            if width > 0.0 && width < height * 0.35 {
                kind.trunk_radius = width * 0.5;
                kind.trunk_height = across.iter().map(|v| v.y.abs()).fold(0.0, f32::max);
            }
        }
        Ok(kind.sanitized())
    }

    pub(super) fn restore_foliage(&mut self, patch: &FoliagePatch) -> Result<()> {
        let id = self
            .arena
            .iter()
            .filter(|node| node.archivable)
            .nth(patch.reference)
            .map(|node| node.id)
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(P, "terrain.labels.foliage_history_target_missing")
                )
            })?;
        let Some(InstanceComponent::Foliage(foliage)) =
            self.arena.get_mut(id).map(|node| &mut node.component)
        else {
            return Err(anyhow!(
                "{}",
                tr!(P, "terrain.errors.foliage_history_target_not_foliage")
            ));
        };
        let cells = Arc::make_mut(&mut foliage.cells);
        for (cell, blob) in &patch.cells {
            match blob {
                Some(blob) => {
                    cells.insert(*cell, blob.clone());
                }
                None => {
                    cells.remove(cell);
                }
            }
        }
        foliage.revision = foliage.revision.wrapping_add(1);
        self.snapshot = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::instance::foliage_brush::{FoliageBrush, FoliageBrushOp};
    use asterune_game_core::instance::{ClassId, FoliageComponent, InstanceComponent, InstanceId};
    use glam::Vec3;

    use crate::StudioDocument;

    fn with_foliage() -> (StudioDocument, InstanceId) {
        let mut document = StudioDocument::blank();
        let slab = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        document
            .set_reflected_property(
                slab,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([200.0, 1.0, 200.0]),
            )
            .unwrap();
        document
            .set_reflected_property(
                slab,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([0.0, -0.5, 0.0]),
            )
            .unwrap();
        let id = document.insert_instance(ClassId::Foliage, None).unwrap();
        (document, id)
    }

    fn count(document: &StudioDocument, id: InstanceId) -> usize {
        document.foliage(id).unwrap().count()
    }

    fn brush(x: f32, seed: u64) -> FoliageBrush {
        FoliageBrush {
            centre: Vec3::new(x, 0.0, 0.0),
            radius: 30.0,
            strength: 1.0,
            seed,
        }
    }

    #[test]
    fn foliage_stroke_is_one_undo_step() {
        let (mut document, id) = with_foliage();
        assert_eq!(count(&document, id), 0);
        document.begin_foliage_stroke(id, "Paint foliage").unwrap();
        for step in 0..4 {
            let r = document
                .foliage_stroke(
                    FoliageBrushOp::Paint { kind: 0 },
                    brush(step as f32 * 20.0 - 30.0, 1),
                )
                .unwrap();
            assert!(r.added > 0, "stamp {step} placed nothing");
        }
        assert!(document.end_foliage_stroke().unwrap() > 0);
        let painted = count(&document, id);
        assert!(painted > 20, "{painted}");
        assert_eq!(document.undo_label(), Some("Paint foliage"));
        let foliage = document.foliage(id).unwrap();
        for (cell, blob) in foliage.cells.iter() {
            for p in blob.rows(*cell).unwrap() {
                assert!(p.position.y.abs() < 0.01, "{:?}", p.position);
            }
        }

        document.begin_foliage_stroke(id, "Erase foliage").unwrap();
        document
            .foliage_stroke(FoliageBrushOp::Erase { kind: None }, brush(0.0, 2))
            .unwrap();
        document.end_foliage_stroke().unwrap();
        let erased = count(&document, id);
        assert!(erased < painted);

        document.undo().unwrap();
        assert_eq!(
            count(&document, id),
            painted,
            "undo puts the erased placements back"
        );
        document.undo().unwrap();
        assert_eq!(
            count(&document, id),
            0,
            "and takes the whole paint stroke back"
        );
        document.redo().unwrap();
        assert_eq!(count(&document, id), painted);
        document.redo().unwrap();
        assert_eq!(count(&document, id), erased);
    }

    fn paint(document: &mut StudioDocument, id: InstanceId, kind: u8) {
        document.begin_foliage_stroke(id, "Paint foliage").unwrap();
        document
            .foliage_stroke(
                FoliageBrushOp::Paint { kind },
                brush(0.0, u64::from(kind) + 1),
            )
            .unwrap();
        document.end_foliage_stroke().unwrap();
    }

    #[test]
    fn foliage_type_changes_are_individually_undoable() {
        use asterune_game_core::instance::FoliageType;
        let (mut document, id) = with_foliage();
        paint(&mut document, id, 0);
        let painted = count(&document, id);
        assert!(painted > 0);
        let mut types = document.foliage(id).unwrap().types.clone();
        types[0].density = 3.5;
        types[0].wind = 7.0;
        document
            .set_foliage_types(id, types, "Edit Tree", false)
            .unwrap();
        let kind = &document.foliage(id).unwrap().types[0];
        assert_eq!((kind.density, kind.wind), (3.5, 1.0));
        assert_eq!(document.undo_label(), Some("Edit Tree"));
        for density in [4.0, 5.0, 6.0] {
            let mut types = document.foliage(id).unwrap().types.clone();
            types[0].density = density;
            document
                .set_foliage_types(id, types, "Edit Tree", true)
                .unwrap();
        }
        document.undo().unwrap();
        assert_eq!(document.foliage(id).unwrap().types[0].density, 3.5);
        let index = document
            .add_foliage_type(id, FoliageType::tree("Pine", 14.0))
            .unwrap();
        assert_eq!(index, 1);
        paint(&mut document, id, 1);
        let both = count(&document, id);
        assert!(both > painted, "{both} {painted}");
        let removed = document.remove_foliage_type(id, 1).unwrap();
        assert_eq!(removed, both - painted);
        assert_eq!(document.foliage(id).unwrap().types.len(), 1);
        assert_eq!(count(&document, id), painted);
        document.undo().unwrap();
        assert_eq!(document.foliage(id).unwrap().types.len(), 2);
        assert_eq!(
            count(&document, id),
            both,
            "undo brings the type and its placements back"
        );
        assert!(
            document
                .set_foliage_types(id, Vec::new(), "x", false)
                .is_err()
        );
        document.remove_foliage_type(id, 1).unwrap();
        assert!(document.remove_foliage_type(id, 0).is_err());
    }

    #[test]
    fn placement_edit_or_removal_is_single_undo_step() {
        let (mut document, id) = with_foliage();
        paint(&mut document, id, 0);
        let painted = count(&document, id);
        let (cell, _) = document
            .foliage(id)
            .unwrap()
            .cells
            .iter()
            .next()
            .map(|(c, b)| (*c, b.clone()))
            .unwrap();
        let before = document.foliage(id).unwrap().placement(cell, 0).unwrap();
        assert!(
            document
                .edit_foliage_placement(id, cell, 0, "Scale placement", |p| Some(
                    asterune_game_core::instance::FoliagePlacement { scale: 255, ..p }
                ))
                .unwrap()
        );
        assert_eq!(
            document
                .foliage(id)
                .unwrap()
                .placement(cell, 0)
                .unwrap()
                .scale,
            255
        );
        assert_eq!(document.undo_label(), Some("Scale placement"));
        assert!(
            document
                .edit_foliage_placement(id, cell, 0, "Delete placement", |_| None)
                .unwrap()
        );
        assert_eq!(count(&document, id), painted - 1);
        document.undo().unwrap();
        document.undo().unwrap();
        assert_eq!(
            document
                .foliage(id)
                .unwrap()
                .placement(cell, 0)
                .unwrap()
                .scale,
            before.scale
        );
        assert!(
            !document
                .edit_foliage_placement(id, cell, 99_999, "x", |_| None)
                .unwrap()
        );
    }

    #[test]
    fn foliage_group_origin_aligns_with_base() {
        let (mut document, _) = with_foliage();
        let model = document.insert_instance(ClassId::Object, None).unwrap();
        document.rename(model, "Tree").unwrap();
        let trunk = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(model),
            )
            .unwrap();
        document
            .set_reflected_property(
                trunk,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([0.5, 4.0, 0.5]),
            )
            .unwrap();
        document
            .set_reflected_property(
                trunk,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([10.0, 2.0, 0.0]),
            )
            .unwrap();
        let crown = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(model),
            )
            .unwrap();
        document
            .set_reflected_property(
                crown,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([3.0, 3.0, 3.0]),
            )
            .unwrap();
        document
            .set_reflected_property(
                crown,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([10.0, 5.0, 0.0]),
            )
            .unwrap();
        let kind = document.foliage_type_from_model(model).unwrap();
        assert_eq!(kind.shapes.len(), 2);
        assert!(kind.shapes[0].sways && !kind.shapes[1].sways);
        assert!(
            (kind.shapes[1].offset[1] - 2.0).abs() < 1e-4,
            "{:?}",
            kind.shapes[1].offset
        );
        assert!(
            (kind.shapes[0].offset[0]).abs() < 1e-4,
            "centred on x: {:?}",
            kind.shapes[0].offset
        );
        assert!(
            (kind.trunk_radius - 0.25).abs() < 1e-4,
            "{}",
            kind.trunk_radius
        );
        assert!((kind.trunk_height - 4.0).abs() < 1e-4);
        assert!(kind.template.ends_with("Tree"), "{}", kind.template);
    }

    #[test]
    fn unchanged_stroke_skips_undo_history() {
        let (mut document, id) = with_foliage();
        let label = document.undo_label().map(str::to_owned);
        document.begin_foliage_stroke(id, "Erase foliage").unwrap();
        document
            .foliage_stroke(FoliageBrushOp::Erase { kind: None }, brush(0.0, 1))
            .unwrap();
        assert_eq!(document.end_foliage_stroke().unwrap(), 0);
        assert_eq!(document.undo_label().map(str::to_owned), label);
        let _ = FoliageComponent::default();
        let _ = InstanceComponent::None;
    }
}
