use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use asterune_runtime::shaders::source_hash;

#[derive(Default)]
struct Reports {
    results: HashMap<u64, Option<String>>,
    fresh: Vec<(u64, Option<String>)>,
}

static REPORTS: Mutex<Option<Reports>> = Mutex::new(None);
static PENDING: AtomicU32 = AtomicU32::new(0);

fn with<R>(use_it: impl FnOnce(&mut Reports) -> R) -> R {
    let mut reports = REPORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    use_it(reports.get_or_insert_with(Reports::default))
}

pub fn report(source: &str, error: Option<String>) {
    let hash = source_hash(source);
    with(|reports| {
        if reports.results.len() > 4096 {
            reports.results.clear();
        }
        reports.results.insert(hash, error.clone());
        reports.fresh.push((hash, error));
    });
}

pub fn compile_result(source: &str) -> Option<Option<String>> {
    with(|reports| reports.results.get(&source_hash(source)).cloned())
}

pub fn take_fresh() -> Vec<(u64, Option<String>)> {
    with(|reports| std::mem::take(&mut reports.fresh))
}

pub(crate) fn set_pending(count: u32) {
    PENDING.store(count, Ordering::Relaxed);
}

pub fn pending() -> u32 {
    PENDING.load(Ordering::Relaxed)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn error_in(scope: wgpu::ErrorScopeGuard) -> Option<wgpu::Error> {
    pollster::block_on(scope.pop())
}

#[cfg(target_family = "wasm")]
pub(crate) fn error_in(scope: wgpu::ErrorScopeGuard) -> Option<wgpu::Error> {
    let error = scope.pop();
    wasm_bindgen_futures::spawn_local(async move {
        if let Some(error) = error.await {
            tracing::error!("GPU: {error}");
        }
    });
    None
}
