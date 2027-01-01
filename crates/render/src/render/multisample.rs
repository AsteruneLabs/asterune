use crate::render::depth::DEPTH_FORMAT;
use crate::render::post::glow::GLOW_FORMAT;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::settings;
use crate::settings::{AntiAliasing, ClientSettings};

#[derive(Clone, Copy)]
struct Sampling {
    samples: u32,
    resolved: bool,
    requested: u32,
}

static SAMPLING_CHOSEN: std::sync::Mutex<Option<Sampling>> = std::sync::Mutex::new(None);

fn chosen() -> std::sync::MutexGuard<'static, Option<Sampling>> {
    SAMPLING_CHOSEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn sampling() -> Sampling {
    *chosen().get_or_insert_with(|| preferred_sampling(settings::current(), None))
}

fn preferred_sampling(settings: ClientSettings, samples: Option<u32>) -> Sampling {
    let requested = preferred_sample_count(settings);
    let samples = samples.unwrap_or(requested);
    Sampling {
        samples,
        resolved: samples > 1 && settings.anti_aliasing() == AntiAliasing::TemporalMultisample,
        requested,
    }
}

pub fn sampling_is_current(settings: ClientSettings) -> bool {
    chosen().is_none_or(|current| serves(current, settings))
}

fn serves(current: Sampling, settings: ClientSettings) -> bool {
    let wanted = preferred_sampling(settings, None);
    current.requested == wanted.requested
        && current.resolved == (wanted.resolved && current.samples > 1)
}

#[must_use = "restore it if the new renderer cannot be made"]
pub struct ForgottenSampling(Option<Sampling>);

pub fn forget_sampling() -> ForgottenSampling {
    ForgottenSampling(chosen().take())
}

pub fn restore_sampling(previous: ForgottenSampling) {
    *chosen() = previous.0;
}

pub(crate) fn world_sample_count() -> u32 {
    sampling().samples
}

pub fn sample_count() -> u32 {
    let sampling = sampling();
    if sampling.resolved {
        1
    } else {
        sampling.samples
    }
}

fn preferred_sample_count(settings: ClientSettings) -> u32 {
    let requested = asterune_env::MSAA.parse::<u32>();
    match requested {
        Some(1) => 1,
        Some(2) => 2,
        Some(_) => 4,
        None if !settings.anti_aliasing().multisampled() => 1,
        None => match settings.profile().msaa_samples {
            2 => 2,
            8 => 8,
            _ => 4,
        },
    }
}

pub(crate) fn world_multisampled() -> bool {
    world_sample_count() > 1
}

pub(crate) fn scene_multisampled() -> bool {
    sample_count() > 1
}

pub(crate) fn world_resolved() -> bool {
    sampling().resolved
}

pub(super) fn scene_resolve_target(target: &wgpu::TextureView) -> Option<&wgpu::TextureView> {
    scene_multisampled().then_some(target)
}

pub(super) fn scene_sampled_shader(source: &str) -> String {
    scene_sampled_shader_for(source, sample_count())
}

pub fn scene_sampled_shader_for(source: &str, samples: u32) -> String {
    let header = format!("const SCENE_SAMPLES: i32 = {samples};\n");
    if samples > 1 {
        return header + source;
    }
    header
        + &source
            .replace("texture_depth_multisampled_2d", "texture_depth_2d")
            .replace("texture_multisampled_2d", "texture_2d")
}

pub(super) fn choose_sample_count(adapter: &wgpu::Adapter, settings: ClientSettings) -> u32 {
    chosen()
        .get_or_insert_with(|| {
            preferred_sampling(settings, Some(supported_sample_count(adapter, settings)))
        })
        .samples
}

fn supported_sample_count(adapter: &wgpu::Adapter, settings: ClientSettings) -> u32 {
    let count = preferred_sample_count(settings);
    if count == 1 {
        return 1;
    }
    let resolved = settings.anti_aliasing() == AntiAliasing::TemporalMultisample;
    let world_targets: &[wgpu::TextureFormat] = if resolved {
        crate::render::post::temporal::WORLD_TARGET_FORMATS
    } else {
        &[]
    };
    let supported = (count == 4
        || adapter
            .features()
            .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES))
        && [HDR_FORMAT, DEPTH_FORMAT, GLOW_FORMAT]
            .iter()
            .chain(world_targets)
            .all(|&format| {
                adapter
                    .get_texture_format_features(format)
                    .flags
                    .sample_count_supported(count)
            });
    if supported {
        count
    } else {
        tracing::warn!("{count}x MSAA not supported; using 4x");
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(anti_aliasing: AntiAliasing, msaa_samples: Option<u32>) -> ClientSettings {
        ClientSettings {
            anti_aliasing: Some(anti_aliasing),
            msaa_samples,
            ..ClientSettings::default()
        }
    }

    #[test]
    fn sampling_uses_only_requested_channels() {
        if asterune_env::MSAA.is_set() {
            return;
        }
        let four = asking(AntiAliasing::Multisample, Some(4));
        let made = preferred_sampling(four, None);
        assert_eq!(made.samples, 4);
        assert!(serves(made, four));
        assert!(!serves(made, asking(AntiAliasing::Multisample, Some(8))));
        assert!(
            !serves(made, asking(AntiAliasing::Temporal, None)),
            "no MSAA wanted"
        );
        assert!(
            !serves(made, asking(AntiAliasing::TemporalMultisample, Some(4))),
            "resolved early"
        );

        let eight = asking(AntiAliasing::Multisample, Some(8));
        let short = preferred_sampling(eight, Some(4));
        assert_eq!((short.samples, short.requested), (4, 8));
        assert!(serves(short, eight));
    }
}
