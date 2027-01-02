mod backdrop;
mod damage;
mod effects;
mod expand;
pub(crate) mod gfx_bridge;
mod pipeline;
mod ramps;
mod render_data;
mod types;
pub(crate) mod world_surfaces;

#[cfg(test)]
mod tests;

pub use self::effects::{reduced_motion, set_gui_clock, set_reduced_motion};
#[cfg(any(test, feature = "test-support"))]
pub use self::expand::render_gui_to_rgba;
pub(crate) use self::pipeline::GuiPipeline;
pub(crate) use self::render_data::WorldSurfaceLayout;
pub use self::render_data::{
    WorldLayerCamera, collect_world_billboards, collect_world_layer_layouts, collect_world_surfaces,
};
pub use self::types::{
    GuiComposition, GuiFocusRing, GuiInteraction, GuiQuad, GuiRenderData, GuiSceneView, GuiSurface,
};
