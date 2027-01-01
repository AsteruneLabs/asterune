use std::cell::Cell;

pub(crate) use super::gi_interface::*;

pub(crate) struct DynamicGi {
    pub(crate) bindings: GiBindings,
    pub(crate) place: Cell<PlaceGi>,
}

impl DynamicGi {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            bindings: GiBindings::new(device, 0, 0),
            place: Cell::new(PlaceGi::default()),
        }
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn generation(&self) -> u32 {
        0
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn reflection_bind_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        stand_in_reflection_group(device, layout)
    }

    pub(crate) fn forget_cameras(&self) {}

    pub(crate) fn forget_meshes(&self) {}
}

pub(crate) fn dynamic_gi_wanted(_preset: bool, _realistic: bool, _place: Option<bool>) -> bool {
    false
}
