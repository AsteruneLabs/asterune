use std::sync::OnceLock;

use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{Entity, OwnerId};

use super::{Entities, SavedRow};
use crate::instance::{ComponentClass, FoliageCell, InstanceArena, InstanceId};

pub struct Chopped {
    pub entity: Entity,
    pub kind: usize,
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

pub trait FoliageBackend: Send + Sync {
    fn step(&mut self, entities: &mut Entities, arena: &InstanceArena, focus: Option<Vec3>);
    fn foliage_kind_of(&self, foliage: InstanceId, asset: u32) -> Option<u32>;
    fn foliage_cell_at(&self, foliage: InstanceId, index: u32) -> Option<FoliageCell>;
    fn chop_foliage(
        &mut self,
        entities: &mut Entities,
        foliage: InstanceId,
        near: Vec3,
        radius: f32,
        choppable: &[bool],
    ) -> Option<(Chopped, SavedRow)>;
    fn remove_foliage_row(
        &mut self,
        entities: &mut Entities,
        foliage: InstanceId,
        cell: u32,
        row: u32,
    );
    fn foliage_owners_into(&self, entities: &Entities, out: &mut Vec<OwnerId>);
    fn foliage_removed(&self, foliage: InstanceId) -> Vec<(FoliageCell, Vec<u32>)>;
    fn foliage_cells_loaded(&self, foliage: InstanceId) -> usize;
}

pub struct FoliageRegistration(pub fn() -> Box<dyn FoliageBackend>);
inventory::collect!(FoliageRegistration);

pub(super) fn step(entities: &mut Entities, arena: &InstanceArena, focus: Option<Vec3>) {
    if entities.foliages.is_none() {
        static BACKEND: OnceLock<Option<&'static FoliageRegistration>> = OnceLock::new();
        let Some(backend) =
            BACKEND.get_or_init(|| inventory::iter::<FoliageRegistration>.into_iter().next())
        else {
            return;
        };
        if arena.component_ids(ComponentClass::Foliage).is_empty() {
            return;
        }
        entities.foliages = Some((backend.0)());
    }
    entities.with_foliage(|backend, entities| backend.step(entities, arena, focus));
}

impl Entities {
    fn with_foliage<R>(
        &mut self,
        use_backend: impl FnOnce(&mut dyn FoliageBackend, &mut Self) -> R,
    ) -> Option<R> {
        let mut backend = self.foliages.take()?;
        let result = use_backend(backend.as_mut(), self);
        self.foliages = Some(backend);
        Some(result)
    }

    pub fn foliage_kind_of(&self, foliage: InstanceId, asset: u32) -> Option<u32> {
        self.foliages.as_ref()?.foliage_kind_of(foliage, asset)
    }

    pub fn foliage_cell_at(&self, foliage: InstanceId, index: u32) -> Option<FoliageCell> {
        self.foliages.as_ref()?.foliage_cell_at(foliage, index)
    }

    pub fn chop_foliage(
        &mut self,
        foliage: InstanceId,
        near: Vec3,
        radius: f32,
        choppable: &[bool],
    ) -> Option<Chopped> {
        let (chopped, removed) = self
            .with_foliage(|backend, entities| {
                backend.chop_foliage(entities, foliage, near, radius, choppable)
            })
            .flatten()?;
        self.publisher
            .note_foliage_removed(foliage, removed.cell, removed.row);
        Some(chopped)
    }

    pub fn remove_foliage_row(&mut self, foliage: InstanceId, cell: u32, row: u32) {
        self.with_foliage(|backend, entities| {
            backend.remove_foliage_row(entities, foliage, cell, row);
        });
    }

    pub(crate) fn foliage_owners(&self) -> Vec<OwnerId> {
        let mut out = Vec::new();
        self.foliage_owners_into(&mut out);
        out
    }

    pub(crate) fn foliage_owners_into(&self, out: &mut Vec<OwnerId>) {
        out.clear();
        if let Some(backend) = &self.foliages {
            backend.foliage_owners_into(self, out);
        }
    }

    pub fn foliage_removed(&self, foliage: InstanceId) -> Vec<(FoliageCell, Vec<u32>)> {
        self.foliages
            .as_ref()
            .map_or_else(Vec::new, |backend| backend.foliage_removed(foliage))
    }

    pub fn foliage_cells_loaded(&self, foliage: InstanceId) -> usize {
        self.foliages
            .as_ref()
            .map_or(0, |backend| backend.foliage_cells_loaded(foliage))
    }
}
