#[cfg(test)]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod headset;
pub mod mesh;
pub mod panel_draw;
pub mod render;
pub mod screenshots;
pub mod settings;

pub mod color;
pub mod text_geometry;
pub use wgpu;

use asterune_project_assets::{self as project_assets, assets};

pub fn fixed_timestep() -> Option<f32> {
    static STEP: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *STEP.get_or_init(|| {
        let seconds: f32 = asterune_env::FIXED_TIMESTEP.string()?.trim().parse().ok()?;
        (seconds > 0.0 && seconds.is_finite()).then_some(seconds)
    })
}
