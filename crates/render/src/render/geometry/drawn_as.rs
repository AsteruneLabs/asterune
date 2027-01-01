use std::rc::Rc;

use super::bundle::StaticInstance;
use crate::render::uniforms::ModelUniforms;
use crate::render::{Geometry, GpuMesh};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DrawnAs {
    Seen,
    #[cfg(feature = "render-shadows")]
    Cast(f32),
}

impl DrawnAs {
    pub(crate) fn casts(self) -> bool {
        self != Self::Seen
    }

    pub(crate) fn geometry(self, mesh: &GpuMesh) -> &Rc<Geometry> {
        match self {
            Self::Seen => &mesh.geometry,
            #[cfg(feature = "render-shadows")]
            Self::Cast(texel) => mesh.caster(texel),
        }
    }

    pub(super) fn geometry_key(self, mesh: &GpuMesh) -> usize {
        Rc::as_ptr(self.geometry(mesh)) as usize
    }

    pub(super) fn revision(self, mesh: &GpuMesh) -> u64 {
        match self {
            Self::Seen => mesh.shadow_revision.get(),
            #[cfg(feature = "render-shadows")]
            Self::Cast(_) => mesh.caster_revision.get(),
        }
    }

    fn shaded_alike(self, model: &ModelUniforms) -> bool {
        model.surface_style <= 1
            && model.render_layer == 0
            && (self.casts() || model.lod_fade == 0.0)
    }

    pub(super) fn can_instance(self, mesh: &GpuMesh) -> bool {
        self.can_instance_with_neon(mesh) && !mesh.is_neon() && !mesh.is_haloless()
    }

    pub(super) fn can_instance_with_neon(self, mesh: &GpuMesh) -> bool {
        mesh.written
            .borrow()
            .as_ref()
            .is_some_and(|model| self.shaded_alike(model))
    }

    pub(super) fn instance(self, mesh: &GpuMesh) -> Option<(StaticInstance, [[f32; 4]; 4])> {
        self.instance_with_neon(mesh)
            .filter(|_| !mesh.is_neon() && !mesh.is_haloless())
    }

    pub(super) fn instance_with_neon(
        self,
        mesh: &GpuMesh,
    ) -> Option<(StaticInstance, [[f32; 4]; 4])> {
        let model = mesh.written.borrow();
        let model = model.as_ref()?;
        self.shaded_alike(model)
            .then(|| (StaticInstance::from_model(*model), model.previous_model))
    }
}
