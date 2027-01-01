use crate::{OpenScenes, StudioProject};
use anyhow::Result;

pub use asterune_studio_services::export::*;

pub fn export(
    project: &StudioProject,
    parked: &OpenScenes,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<ExportOutcome> {
    export_with_shader_check(
        project,
        parked,
        templates,
        request,
        asterune_engine::shaders::check_with_renderer,
    )
}

pub fn prepare(
    project: &StudioProject,
    parked: &OpenScenes,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<Prepared> {
    prepare_from(&ExportSource::take(project, parked)?, templates, request)
}

pub fn prepare_from(
    project: &ExportSource,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<Prepared> {
    prepare_with_shader_check(
        project,
        templates,
        request,
        asterune_engine::shaders::check_with_renderer,
    )
}
