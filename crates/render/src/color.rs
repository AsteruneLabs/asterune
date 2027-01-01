use glam::Vec3;

pub use asterune_core_types::color::srgb_channel_to_linear;

pub fn srgb_to_linear(value: Vec3) -> Vec3 {
    value
        .clamp(Vec3::ZERO, Vec3::ONE)
        .map(srgb_channel_to_linear)
}

pub fn srgb_to_linear_unbounded(value: Vec3) -> Vec3 {
    value.map(|channel| {
        if channel <= 1.0 {
            srgb_channel_to_linear(channel.max(0.0))
        } else {
            1.0 + (channel - 1.0) * (2.4 / 1.055)
        }
    })
}
