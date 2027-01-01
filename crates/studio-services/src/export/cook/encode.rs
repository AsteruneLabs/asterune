use anyhow::{Context, Result};
use asterune_core_types::assets;
use asterune_texture::{BC7_ENCODER, Effort, Format};

pub fn encode_texture(input: &[u8]) -> Result<Vec<u8>> {
    let image = asterune_project_assets::decode_image(input)?.to_rgba8();
    let (width, height) = image.dimensions();
    anyhow::ensure!(
        width % 4 == 0 && height % 4 == 0,
        "{width}×{height} is invalid for block compression. Both dimensions must be multiples of 4"
    );
    anyhow::ensure!(
        width.max(height) <= assets::MAX_IMAGE_EDGE,
        "{width}×{height} exceeds the maximum texture size"
    );
    let encode = BC7_ENCODER.context("this build has no texture encoder")?;
    let opaque = image.pixels().all(|pixel| pixel[3] == 255);
    let mut levels = Vec::new();
    let mut current = image;
    loop {
        let (w, h) = current.dimensions();
        levels.push(encode(w, h, current.as_raw(), opaque, Effort::Best));
        if w == 1 && h == 1 {
            break;
        }
        current = image::imageops::resize(
            &current,
            (w / 2).max(1),
            (h / 2).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    asterune_texture::write_dds(Format::Bc7, width, height, &levels)
        .context("the encoder made levels of the wrong size")
}

pub fn encode_vorbis(input: &[u8], quality: f32, digest: &str) -> Result<Vec<u8>> {
    use std::num::{NonZeroU8, NonZeroU32};
    let pcm = asterune_audio::decode_planar(input).map_err(|error| anyhow::anyhow!(error))?;
    anyhow::ensure!(pcm.frames() > 0, "audio has no samples");
    let rate = NonZeroU32::new(pcm.sample_rate).context("invalid audio sample rate (0)")?;
    let channels =
        NonZeroU8::new(u8::try_from(pcm.channels.len()).context("too many audio channels")?)
            .context("audio has no channels")?;
    let serial = i32::from_str_radix(&digest[..7], 16).unwrap_or(1);
    let mut builder =
        vorbis_rs::VorbisEncoderBuilder::new_with_serial(rate, channels, Vec::new(), serial);
    builder.bitrate_management_strategy(vorbis_rs::VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: quality.clamp(-0.1, 1.0),
    });
    let mut encoder = builder
        .build()
        .map_err(|error| anyhow::anyhow!("failed to initialize Vorbis encoder: {error}"))?;
    const BLOCK: usize = 4096;
    let frames = pcm.frames();
    let mut start = 0;
    while start < frames {
        let end = (start + BLOCK).min(frames);
        let block: Vec<&[f32]> = pcm
            .channels
            .iter()
            .map(|channel| &channel[start..end])
            .collect();
        encoder
            .encode_audio_block(&block)
            .map_err(|error| anyhow::anyhow!("encoding failed: {error}"))?;
        start = end;
    }
    encoder
        .finish()
        .map_err(|error| anyhow::anyhow!("encoding failed: {error}"))
}
