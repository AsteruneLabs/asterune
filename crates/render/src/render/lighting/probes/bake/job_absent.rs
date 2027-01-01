use asterune_runtime::baked_lighting::BakeOwner;

use super::{BakeOutcome, BakeProgress, BakeRequest};
use crate::render::TerrainScene;
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::Gfx;

pub(crate) struct BakeKit;

pub(crate) struct BakeJob {
    outcome: Option<BakeOutcome>,
}

const UNAVAILABLE: &str = "this build cannot bake lighting: baking needs the render-shadows module";

impl Gfx {
    pub fn start_bake(&mut self, _request: BakeRequest) {
        self.bake = Some(Box::new(BakeJob {
            outcome: Some(BakeOutcome::Failed(UNAVAILABLE.to_owned())),
        }));
    }

    pub fn set_bake_frame_budget(&mut self, _budget: asterune_platform::time::Duration) {}

    pub fn cancel_bake(&mut self) {}

    pub fn bake_progress(&self) -> Option<BakeProgress> {
        None
    }

    pub fn baking(&self) -> Option<BakeOwner> {
        None
    }

    pub fn take_bake_outcome(&mut self) -> Option<BakeOutcome> {
        self.bake.take().and_then(|mut job| job.outcome.take())
    }

    pub(crate) fn bake_step(
        &mut self,
        _meshes: &[&GpuMesh],
        _static_world: Option<&WorldRenderBundle>,
        _terrain: Option<&TerrainScene>,
    ) {
    }
}
