use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use asterune_game_core::instance::object::curve_terrain;
use asterune_game_core::instance::terrain::TerrainField;
use asterune_game_core::instance::terrain::field::FieldChanges;
use asterune_game_core::instance::terrain::tiles::{
    BRICK_CELLS, BRICK_SIDE, HEIGHT_CELL, OFFSET_CELL, TILE_SIDE, TileKey,
};
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId, TerrainComponent};

use super::{Document, HistoryState};
use crate::text::{Policy, tr};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TerrainPatch {
    reference: usize,
    tiles: Vec<u8>,
}

impl TerrainPatch {
    pub(crate) fn bytes(&self) -> usize {
        self.tiles.len()
    }
}

pub(crate) struct TerrainStroke {
    label: String,
    base: TerrainField,
    generation: u64,
    revision: u64,
}

pub struct PreparedTerrainEdit {
    field: TerrainField,
    base: TerrainField,
    changes: FieldChanges,
    keys: Vec<TileKey>,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl PreparedTerrainEdit {
    pub fn build<E>(
        mut field: TerrainField,
        edit: impl FnOnce(&mut TerrainField) -> Result<(), E>,
    ) -> Result<Self, E> {
        let base = field.clone();
        let (generation, revision) = (field.generation(), field.revision());
        edit(&mut field)?;
        let changes = field.changes_since(generation, revision);
        let keys = field.differing_tiles(&base);
        Ok(Self {
            before: base.encode_tiles(&keys),
            after: field.encode_tiles(&keys),
            field,
            base,
            changes,
            keys,
        })
    }

    pub fn changed(&self) -> usize {
        self.keys.len()
    }
}

fn meet(ours: &[TileKey], theirs: &[TileKey]) -> bool {
    const CELL: i32 = 4;
    let cells = |tile: i32, side: f32| {
        let side = side as i32 / CELL;
        tile * side..(tile + 1) * side
    };
    let columns = |key: &TileKey| {
        let (x, z, side) = match *key {
            TileKey::Height { z, x } => (x, z, TILE_SIDE as f32 * HEIGHT_CELL),
            TileKey::Offset { z, x } => (x, z, TILE_SIDE as f32 * OFFSET_CELL),
            TileKey::Brick { level, z, x, .. } => {
                (x, z, BRICK_SIDE as f32 * BRICK_CELLS[level as usize])
            }
            TileKey::Palette => return Vec::new(),
        };
        cells(z, side)
            .flat_map(|z| cells(x, side).map(move |x| (z, x)))
            .collect::<Vec<_>>()
    };
    let landscape = |keys: &[TileKey]| -> HashSet<(i32, i32)> {
        keys.iter()
            .filter(|key| !matches!(key, TileKey::Brick { .. }))
            .flat_map(columns)
            .collect()
    };
    let bricks = |keys: &[TileKey]| -> HashSet<(i32, i32, i32)> {
        keys.iter()
            .filter_map(|key| match *key {
                TileKey::Brick { level, y, .. } => {
                    Some((key, y, BRICK_SIDE as f32 * BRICK_CELLS[level as usize]))
                }
                _ => None,
            })
            .flat_map(|(key, y, side)| {
                columns(key)
                    .into_iter()
                    .flat_map(move |(z, x)| cells(y, side).map(move |y| (y, z, x)))
            })
            .collect()
    };
    let over = |keys: &[TileKey], landscape: &HashSet<(i32, i32)>| {
        keys.iter()
            .flat_map(columns)
            .any(|column| landscape.contains(&column))
    };
    if ours.is_empty() || theirs.is_empty() {
        return false;
    }
    let palette = |keys: &[TileKey]| keys.contains(&TileKey::Palette);
    (palette(ours) && palette(theirs))
        || over(ours, &landscape(theirs))
        || over(theirs, &landscape(ours))
        || !bricks(ours).is_disjoint(&bricks(theirs))
}

impl<P: Policy> Document<P> {
    pub fn commit_terrain_edit(
        &mut self,
        label: String,
        prepared: PreparedTerrainEdit,
    ) -> Result<()> {
        self.settle_preview()?;
        if self.terrain_stroke_active() {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "terrain.messages.terrain_changed_during_operation_retry_after_stroke"
                )
            ));
        }
        let reference = self
            .terrain_reference()
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.labels.place_no_terrain")))?;
        let field = self.terrain_field_mut()?;
        if prepared.keys.is_empty() {
            return Ok(());
        }
        if meet(&field.differing_tiles(&prepared.base), &prepared.keys) {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "terrain.messages.terrain_changed_during_operation_result_discarded"
                )
            ));
        }
        if prepared.changes.full {
            for key in &prepared.keys {
                field.put(*key, prepared.field.tile(key), None);
            }
        } else {
            field.follow(&prepared.field, &prepared.changes);
        }
        self.sync_ground();
        self.record_terrain(label, reference, prepared.before, prepared.after);
        Ok(())
    }

    fn record_terrain(&mut self, label: String, reference: usize, before: Vec<u8>, after: Vec<u8>) {
        self.snapshot = None;
        self.arena.drain_events();
        let mut changes = self.terrain_changes();
        self.settle_changes(&mut changes, Default::default());
        let patch =
            |tiles: Vec<u8>| HistoryState::Terrain(Arc::new(TerrainPatch { reference, tiles }));
        self.record_edit(
            label,
            None,
            patch(before),
            patch(after),
            changes,
            Default::default(),
        );
    }

    fn terrain_changes(&self) -> super::changes::ChangeSet {
        match self.terrain_id() {
            Some(id) => super::changes::ChangeSet::touched(&self.arena, &[id], &["Ground"]),
            None => Default::default(),
        }
    }

    pub fn terrain_id(&self) -> Option<InstanceId> {
        let world_root = self.arena.children(self.root).into_iter().find(|id| {
            self.arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::World)
        })?;
        self.arena.children(world_root).into_iter().find(|id| {
            self.arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::Terrain)
        })
    }

    pub(super) fn sync_ground(&mut self) {
        if let Some(terrain) = self.terrain_id() {
            curve_terrain::sync(&mut self.arena, terrain);
        }
    }

    pub fn terrain(&self) -> Option<&TerrainComponent> {
        match &self.arena.get(self.terrain_id()?)?.component {
            InstanceComponent::Terrain(terrain) => Some(terrain),
            _ => None,
        }
    }

    fn terrain_field_mut(&mut self) -> Result<&mut TerrainField> {
        if let Some(reason) = &self.locked {
            return Err(anyhow!("{reason}"));
        }
        let id = self
            .terrain_id()
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.labels.place_no_terrain")))?;
        if self.is_locked(id) {
            return Err(anyhow!("{}", tr!(P, "terrain.labels.terrain_locked")));
        }
        match self.arena.get_mut(id).map(|node| &mut node.component) {
            Some(InstanceComponent::Terrain(terrain)) => Ok(&mut terrain.field),
            _ => Err(anyhow!("{}", tr!(P, "terrain.labels.place_no_terrain"))),
        }
    }

    fn terrain_reference(&self) -> Option<usize> {
        let id = self.terrain_id()?;
        self.arena
            .iter()
            .filter(|node| node.archivable)
            .position(|node| node.id == id)
    }

    pub fn terrain_stroke_active(&self) -> bool {
        self.terrain_stroke.is_some()
    }

    pub fn begin_terrain_stroke(&mut self, label: &str) -> Result<()> {
        self.settle_preview()?;
        if self.terrain_stroke.is_some() {
            self.end_terrain_stroke()?;
        }
        let field = self.terrain_field_mut()?;
        let base = field.clone();
        let (generation, revision) = (field.generation(), field.revision());
        self.terrain_stroke = Some(TerrainStroke {
            label: label.to_owned(),
            base,
            generation,
            revision,
        });
        Ok(())
    }

    pub fn terrain_stroke<T>(&mut self, edit: impl FnOnce(&mut TerrainField) -> T) -> Result<T> {
        if self.terrain_stroke.is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "terrain.labels.no_terrain_stroke_progress")
            ));
        }
        let field = self.terrain_field_mut()?;
        Ok(edit(field))
    }

    pub fn end_terrain_stroke(&mut self) -> Result<usize> {
        let Some(stroke) = self.terrain_stroke.take() else {
            return Ok(0);
        };
        let reference = self
            .terrain_reference()
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.labels.place_no_terrain")))?;
        let field = &self
            .terrain()
            .ok_or_else(|| anyhow!("{}", tr!(P, "terrain.labels.place_no_terrain")))?
            .field;
        let changes = field.changes_since(stroke.generation, stroke.revision);
        let keys: Vec<TileKey> = if changes.full {
            field.differing_tiles(&stroke.base)
        } else {
            let mut keys: Vec<TileKey> = changes.tiles().into_iter().collect();
            keys.retain(|key| field.tile(key) != stroke.base.tile(key));
            keys
        };
        if keys.is_empty() {
            return Ok(0);
        }
        let (before, after) = (stroke.base.encode_tiles(&keys), field.encode_tiles(&keys));
        self.record_terrain(stroke.label, reference, before, after);
        Ok(keys.len())
    }

    pub fn terrain_edit<T>(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut TerrainField) -> Result<T>,
    ) -> Result<T> {
        self.settle_preview()?;
        self.begin_terrain_stroke(label)?;
        let result = match self.terrain_stroke(edit) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) | Err(error) => {
                if let Some(stroke) = self.terrain_stroke.take()
                    && let Ok(field) = self.terrain_field_mut()
                {
                    field.adopt(&stroke.base);
                }
                return Err(error);
            }
        };
        self.end_terrain_stroke()?;
        Ok(result)
    }

    pub(super) fn restore_terrain(&mut self, patch: &TerrainPatch) -> Result<()> {
        let id = self
            .arena
            .iter()
            .filter(|node| node.archivable)
            .nth(patch.reference)
            .map(|node| node.id)
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(P, "terrain.labels.terrain_history_target_missing")
                )
            })?;
        let Some(InstanceComponent::Terrain(terrain)) =
            self.arena.get_mut(id).map(|node| &mut node.component)
        else {
            return Err(anyhow!(
                "{}",
                tr!(P, "terrain.errors.terrain_history_target_not_terrain")
            ));
        };
        terrain.field.apply_tiles(&patch.tiles).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    P,
                    "terrain.messages.unreadable_terrain_history_error",
                    error = error.to_string()
                )
            )
        })?;
        self.snapshot = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::instance::object::{Recipe, TerrainStamp};
    use asterune_game_core::instance::terrain::sculpt::{Brush, SculptOp};
    use asterune_game_core::instance::terrain::shapes::Shape;
    use asterune_game_core::instance::terrain::{TerrainField, TerrainMaterial};
    use asterune_game_core::terrain::compose::HeightSampler;
    use asterune_game_core::terrain::sculpt::sculpt;
    use asterune_game_core::terrain::{edit, landscape, query};
    use glam::{IVec2, Quat, Vec3};

    use crate::StudioDocument;

    fn solid(document: &StudioDocument, at: Vec3) -> bool {
        query::sample(&document.terrain().unwrap().field, at).distance < 0.0
    }

    fn block(field: &mut TerrainField, center: Vec3, size: Vec3) {
        let shape = Shape::Block {
            position: center,
            rotation: Quat::IDENTITY,
            size,
        };
        edit::fill(field, &shape, Some(TerrainMaterial::ROCK));
    }

    #[test]
    fn stroke_is_one_undo_step() {
        let mut document = StudioDocument::blank();
        document.begin_terrain_stroke("Add terrain").unwrap();
        for step in 0..5 {
            document
                .terrain_stroke(|field| {
                    sculpt(
                        field,
                        SculptOp::Add,
                        &Brush {
                            center: Vec3::new(step as f32 * 6.0, 0.0, 0.0),
                            radius: 8.0,
                            strength: 1.0,
                            ..Brush::default()
                        },
                    )
                })
                .unwrap();
        }
        assert!(document.end_terrain_stroke().unwrap() > 0);
        let dabs = [Vec3::ZERO, Vec3::X * 24.0];
        assert!(dabs.iter().all(|at| solid(&document, *at)));
        assert!(document.is_dirty());
        assert_eq!(document.undo_label(), Some("Add terrain"));

        document.undo().unwrap();
        assert!(document.terrain().unwrap().field.is_empty());
        document.redo().unwrap();
        assert!(dabs.iter().all(|at| solid(&document, *at)));
    }

    #[test]
    fn terrain_edits_mix_with_document_edits() {
        let mut document = StudioDocument::blank();
        document
            .terrain_edit("Fill", |field| {
                block(field, Vec3::ZERO, Vec3::splat(4.0));
                Ok(())
            })
            .unwrap();
        let part = document.insert_object(Recipe::Block, None).unwrap();
        document
            .terrain_edit("Clear", |field| {
                field.clear();
                Ok(())
            })
            .unwrap();
        assert!(!solid(&document, Vec3::ZERO));
        document.undo().unwrap();
        assert!(solid(&document, Vec3::ZERO));
        document.undo().unwrap();
        assert!(document.arena().get(part).is_none());
        assert!(solid(&document, Vec3::ZERO), "terrain as it was then");
        document.undo().unwrap();
        assert!(!solid(&document, Vec3::ZERO));
        let bytes = document.to_astx().unwrap();
        assert!(StudioDocument::from_astx(&bytes).is_ok());
    }

    fn hill(size: Vec3) -> (StudioDocument, u64) {
        let mut document = StudioDocument::blank();
        document
            .terrain_edit("Land", |field| {
                let heights = vec![0.0; 129 * 129];
                let grass = TerrainMaterial::GRASS;
                let side = IVec2::splat(129);
                landscape::lay_heights(field, IVec2::splat(-64), side, &heights, grass);
                Ok(())
            })
            .unwrap();
        let stamp = TerrainStamp {
            shape: TerrainStamp::MOUNTAIN,
            size,
            ..TerrainStamp::default()
        };
        let id = document.add_stamp("Hill", Vec3::ZERO, stamp).unwrap();
        (document, id)
    }

    fn peak(document: &StudioDocument, x: f32) -> f32 {
        let mut heights = HeightSampler::new(&document.terrain().unwrap().field);
        (-16..=16)
            .flat_map(|z| (-16..=16).map(move |dx| (x + dx as f32, z as f32)))
            .map(|(x, z)| heights.height_at(x, z))
            .fold(f32::MIN, f32::max)
    }

    #[test]
    fn terrain_tracks_stamp_drag_and_undo() {
        use crate::document::TransformProperty;
        let (mut document, id) = hill(Vec3::new(30.0, 12.0, 30.0));
        assert!(peak(&document, 0.0) > 8.0);
        document
            .transform(TransformProperty::Position, &[(id, [40.0, 0.0, 0.0])])
            .unwrap();
        assert_eq!(peak(&document, 0.0), 0.0);
        assert!(peak(&document, 40.0) > 8.0);
        document.undo().unwrap();
        assert!(peak(&document, 0.0) > 8.0);
        assert_eq!(peak(&document, 40.0), 0.0);
        document.redo().unwrap();
        assert!(peak(&document, 40.0) > 8.0);
    }

    #[test]
    fn document_open_applies_terrain_features() {
        let (document, _) = hill(Vec3::new(30.0, 12.0, 30.0));
        let bytes = document.to_astx().unwrap();
        let opened = StudioDocument::from_astx(&bytes).unwrap();
        assert_eq!(peak(&opened, 0.0), peak(&document, 0.0));
        assert!(peak(&opened, 0.0) > 8.0);
    }

    #[test]
    fn document_step_shares_map() {
        let mut document = StudioDocument::blank();
        document
            .terrain_edit("Fill", |field| {
                for x in -4..4 {
                    for z in -4..4 {
                        let at = Vec3::new(x as f32, 0.0, z as f32) * 16.0;
                        block(field, at, Vec3::new(9.0, 7.0, 11.0));
                    }
                }
                Ok(())
            })
            .unwrap();
        let whole = document.terrain().unwrap().field.bytes();
        let before = document.history_bytes();
        for _ in 0..8 {
            document.insert_object(Recipe::Block, None).unwrap();
        }
        let per_step = (document.history_bytes() - before) / 8;
        assert!(
            per_step * 4 < whole,
            "a step costs {per_step} bytes; the map alone takes {whole}"
        );
        for _ in 0..8 {
            document.undo().unwrap();
        }
        assert!(solid(&document, Vec3::ZERO));
    }

    #[test]
    fn failed_edit_preserves_terrain() {
        let mut document = StudioDocument::blank();
        let result: anyhow::Result<()> = document.terrain_edit("Broken", |field| {
            block(field, Vec3::ZERO, Vec3::splat(4.0));
            anyhow::bail!("no")
        });
        assert!(result.is_err());
        assert!(document.terrain().unwrap().field.is_empty());
        assert!(!document.can_undo());
    }

    #[test]
    fn concurrent_terrain_change_rejects_background_edit() {
        use super::PreparedTerrainEdit;
        let mut document = StudioDocument::blank();
        let start = document.terrain().unwrap().field.clone();
        let relayer = |variant: &str| {
            PreparedTerrainEdit::build(start.clone(), |field| {
                let grass = TerrainMaterial::GRASS.index();
                field.edit_palette(|palette| {
                    palette.entries.entry(grass).or_default().variant = Some(variant.to_owned());
                });
                Ok::<_, ()>(())
            })
            .unwrap()
        };
        let looks = [relayer("Meadow"), relayer("Heath")];
        let prepare = |at: Vec3| {
            PreparedTerrainEdit::build(start.clone(), |field| {
                block(field, at, Vec3::splat(4.0));
                Ok::<_, ()>(())
            })
            .unwrap()
        };
        let (near, same, far) = (Vec3::ZERO, Vec3::ZERO, Vec3::X * 200.0);
        let (first, clash, apart) = (prepare(near), prepare(same), prepare(far));
        document.commit_terrain_edit("First".into(), first).unwrap();
        assert!(document.commit_terrain_edit("Clash".into(), clash).is_err());
        document.commit_terrain_edit("Apart".into(), apart).unwrap();
        assert!(solid(&document, near) && solid(&document, far));
        let [meadow, heath] = looks;
        document
            .commit_terrain_edit("Meadow".into(), meadow)
            .unwrap();
        assert!(document.commit_terrain_edit("Heath".into(), heath).is_err());

        let start = document.terrain().unwrap().field.clone();
        let lay = |corner: i32| {
            PreparedTerrainEdit::build(start.clone(), |field| {
                let corner = IVec2::splat(corner);
                landscape::flat(field, corner, corner + 60, 5.0, TerrainMaterial::GRASS);
                Ok::<_, ()>(())
            })
            .unwrap()
        };
        let (under, beside) = (lay(0), lay(-512));
        document
            .terrain_edit("Newer", |field| {
                block(field, Vec3::splat(20.0), Vec3::splat(4.0));
                Ok(())
            })
            .unwrap();
        assert!(document.commit_terrain_edit("Under".into(), under).is_err());
        document
            .commit_terrain_edit("Beside".into(), beside)
            .unwrap();
    }
}
