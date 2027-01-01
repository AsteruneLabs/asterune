use super::WorldError;
use crate::instance::{ClassId, InstanceId};
use crate::materials::{MaterialLibrary, MaterialManifest};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct MaterialsRef<'w> {
    world: &'w World,
}

impl<'w> MaterialsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Materials => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Materials")),
        }
    }
}

pub type MaterialsMut<'w> = MaterialsRef<'w>;

#[asterune_macros::api(class = "Materials", family = "material_service.library", read = MaterialsRef)]
impl MaterialsRef<'_> {
    /// How many materials have pictures: the built-in ones and the project's.
    #[api(property = "Count", read_only, ty = "number")]
    pub fn count(&self) -> i64 {
        self.world.material_library().material_count() as i64
    }

    /// Who made the pictures and under which licence: the built-in library
    /// first, then each project material.
    #[api(
        method = "GetCredits",
        returns = "{ MaterialCredit }",
        parallel = "ReadParallel"
    )]
    pub fn credits(&self) -> Result<Vec<MaterialManifest>, WorldError> {
        let library = self.world.material_library();
        Ok(library
            .built_in()
            .into_iter()
            .chain(library.assets())
            .cloned()
            .collect())
    }

    /// Whether `material` is drawn with pictures (from `asset` when it has
    /// them, else the built-in library); otherwise it is drawn flat.
    #[api(
        method = "HasPictures",
        args = "material, asset",
        arg_types = "EnumItem | string, string?",
        parallel = "ReadParallel"
    )]
    pub fn has_pictures(
        &self,
        material: crate::world_api::Material,
        asset: Option<String>,
    ) -> Result<bool, WorldError> {
        Ok(self
            .world
            .material_library()
            .resolve(asset.as_deref().unwrap_or(""), material.index())
            .is_some_and(|resolved| !resolved.definition().maps.is_empty()))
    }
}

impl World {
    pub fn material_library(&self) -> &MaterialLibrary {
        &self.material_library
    }

    pub fn set_material_library(&mut self, library: MaterialLibrary) {
        self.material_library = library;
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn materials(&self) -> Option<MaterialsRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Materials)?;
        MaterialsRef::of(self.world, id).ok()
    }
}
