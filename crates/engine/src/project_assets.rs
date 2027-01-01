pub(crate) use asterune_project_assets::decode_environment;
pub use asterune_project_assets::{
    bounded_image_limits, compile_located, compile_material, decode_image, probe_color_grade,
    probe_image, probe_image_bytes, probe_light_profile,
};

#[cfg(test)]
pub(crate) static PROJECT_ROOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
