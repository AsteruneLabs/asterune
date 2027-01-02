use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

pub use asterune_shaders::*;

thread_local! {
    static CURRENT: RefCell<Option<Arc<ShaderSet>>> = const { RefCell::new(None) };
}

pub fn install(set: Arc<ShaderSet>) {
    install_current(Some(set));
}

pub(crate) fn install_current(set: Option<Arc<ShaderSet>>) {
    CURRENT.with(|current| *current.borrow_mut() = set);
}

pub fn current() -> Option<Arc<ShaderSet>> {
    CURRENT.with(|current| current.borrow().clone())
}

pub(crate) fn overridden() -> bool {
    current().is_some_and(|set| !set.is_empty())
}

pub fn wgsl<'a>(source: Cow<'a, str>) -> wgpu::ShaderSource<'a> {
    let source = match current() {
        Some(set) => set.resolve(source),
        None => source,
    };
    wgpu::ShaderSource::Wgsl(source)
}

pub(crate) fn module<'a>(
    device: &wgpu::Device,
    label: &str,
    source: impl Into<Cow<'a, str>>,
) -> wgpu::ShaderModule {
    let descriptor = wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgsl(source.into()),
    };
    create_module(device, descriptor, true)
}

pub(crate) fn create_module(
    device: &wgpu::Device,
    descriptor: wgpu::ShaderModuleDescriptor<'_>,
    built_in: bool,
) -> wgpu::ShaderModule {
    let descriptor = for_browsers(descriptor);
    if !cfg!(target_vendor = "apple") || !built_in || overridden() {
        return device.create_shader_module(descriptor);
    }
    let checks = wgpu::ShaderRuntimeChecks {
        force_loop_bounding: false,
        ..wgpu::ShaderRuntimeChecks::checked()
    };
    // SAFETY: only the loop bound is left out, and every loop in the built-in
    // shaders ends.
    unsafe { device.create_shader_module_trusted(descriptor, checks) }
}

pub(crate) fn for_browsers(
    mut descriptor: wgpu::ShaderModuleDescriptor<'_>,
) -> wgpu::ShaderModuleDescriptor<'_> {
    #[cfg(all(test, feature = "shader-check"))]
    crate::render::tests::shader_check::record(&descriptor);
    if cfg!(target_family = "wasm")
        && let wgpu::ShaderSource::Wgsl(source) = &mut descriptor.source
    {
        source
            .to_mut()
            .insert_str(0, "diagnostic(off, derivative_uniformity);\n");
    }
    descriptor
}

pub(crate) fn writes_before_reading() -> wgpu::PipelineCompilationOptions<'static> {
    wgpu::PipelineCompilationOptions {
        zero_initialize_workgroup_memory: overridden(),
        ..Default::default()
    }
}

pub fn check_with_renderer(
    overrides: Vec<ShaderOverride>,
) -> anyhow::Result<(Vec<ShaderProblem>, Vec<(String, usize)>)> {
    let set = Arc::new(ShaderSet::new(overrides));
    let previous = current();
    install(set.clone());
    let built = crate::render::Gfx::new_offscreen(16, 16);
    install_current(previous);
    built?;
    Ok((set.problems(), set.uses()))
}

pub fn validate(candidates: &[ShaderOverride]) -> Vec<ShaderProblem> {
    if let Ok((problems, _)) = check_with_renderer(candidates.to_vec()) {
        return problems;
    }
    let set = ShaderSet::new(candidates.to_vec());
    for (_, source) in crate::render::shaders::assembled_sources() {
        let _ = set.resolve(Cow::Borrowed(source));
    }
    set.problems()
}
