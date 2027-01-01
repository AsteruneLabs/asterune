use super::*;

pub const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;

pub(super) const FULL_DECODE_BYTES: usize = 16 * 1024 * 1024;

pub fn import_model_textures(root: &Path, plan: &asterune_mesh_import::ImportPlan) -> Result<()> {
    asterune_studio_document::asset_store::import_model_textures::<crate::i18n::StudioPolicy>(
        root, plan,
    )
}

pub(super) fn new_id() -> String {
    use rand::RngExt;
    let bytes: [u8; 16] = rand::rng().random();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn source_name(source: &Path) -> String {
    source
        .file_name()
        .map(|name| name.to_string_lossy().chars().take(128).collect())
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct Prepared {
    pub kind: AssetKind,
    pub format: String,
    pub extension: &'static str,
    pub bytes: Vec<u8>,
    pub source_bytes: u64,
    pub suggested_name: String,
    pub source: String,
    pub size: Option<(u32, u32)>,
    pub original_size: Option<(u32, u32)>,
    pub seconds: Option<f64>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
    pub notes: Vec<String>,
    pub copy_from: Option<PathBuf>,
}

pub(super) fn read_source(source: &Path) -> Result<Vec<u8>> {
    let metadata = asterune_platform::fs::symlink_metadata(source).with_context(|| {
        tr!(
            "materials.errors.unable_read_file",
            file = source.display().to_string()
        )
    })?;
    let metadata = if metadata.file_type().is_symlink() {
        asterune_platform::fs::metadata(source).with_context(|| {
            tr!(
                "materials.messages.file_broken_link",
                file = source.display().to_string()
            )
        })?
    } else {
        metadata
    };
    if !metadata.is_file() {
        bail!(
            "{}",
            tr!(
                "materials.errors.file_not_file",
                file = source.display().to_string()
            )
        );
    }
    assets::read_limited(source, MAX_SOURCE_BYTES).map_err(|error| anyhow!("{error}"))
}

pub fn kind_of(source: &Path) -> Option<AssetKind> {
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if IMPORT_IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return Some(AssetKind::Image);
    }
    if AssetKind::Audio.extensions().contains(&extension.as_str()) {
        return Some(AssetKind::Audio);
    }
    [
        AssetKind::LightProfile,
        AssetKind::ColorGrade,
        AssetKind::Font,
        AssetKind::Video,
        AssetKind::VolumeTexture,
    ]
    .into_iter()
    .find(|kind| kind.extensions().contains(&extension.as_str()))
}

fn prepare_volume_texture(bytes: Vec<u8>, name: &str, source: &Path) -> Result<Prepared> {
    let kind = AssetKind::VolumeTexture;
    if bytes.len() as u64 > kind.max_bytes() {
        bail!(
            "{}",
            tr!(
                "assets.errors.file_too_large_kind",
                file = source_name(source),
                megabytes = kind.max_bytes() / (1024 * 1024)
            )
        );
    }
    let [width, height, depth] = asterune_texture::volume::read_ktx2_volume(&bytes)
        .map(|_| asterune_texture::volume::probe_ktx2_volume(&bytes).expect("read above"))
        .map_err(|error| {
            anyhow!(
                "{}: {error}",
                tr!(
                    "materials.errors.failed_import_file",
                    file = source_name(source)
                )
            )
        })?;
    let mut notes = vec![tr!(
        "assets.import.volume_texture_size",
        width = width,
        height = height,
        depth = depth
    )];
    let edge = asterune_texture::volume::MAX_VOLUME_EDGE;
    if width.max(height).max(depth) > edge {
        notes.push(tr!("assets.import.volume_texture_reduced", edge = edge));
    }
    Ok(Prepared {
        kind,
        format: "KTX2".to_owned(),
        extension: "ktx2",
        source_bytes: bytes.len() as u64,
        bytes,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: Some((width, height)),
        original_size: None,
        seconds: None,
        channels: None,
        sample_rate: None,
        notes,
        copy_from: None,
    })
}

pub const IMPORT_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "bmp", "tga", "gif", "dds", "hdr",
];

pub fn prepare(source: &Path) -> Result<Prepared> {
    if kind_of(source) == Some(AssetKind::Video) {
        return prepare_video(source);
    }
    let bytes = read_source(source)?;
    let name = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if let Some(format) = sniff_audio(&bytes) {
        return prepare_audio(bytes, format, &name, source, &extension);
    }
    match kind_of(source) {
        Some(kind @ (AssetKind::LightProfile | AssetKind::ColorGrade)) => {
            prepare_lighting(bytes, kind, &name, source)
        }
        Some(AssetKind::Font) => prepare_font(bytes, &name, source, &extension),
        Some(AssetKind::VolumeTexture) => prepare_volume_texture(bytes, &name, source),
        _ if extension == "dds" || extension == "hdr" => {
            prepare_kept_image(bytes, &name, source, &extension)
        }
        Some(AssetKind::Audio) => bail!(
            "{}",
            tr!(
                "materials.messages.audio_extension_not_match_supported_formats_file",
                file = source_name(source)
            )
        ),
        _ => prepare_image(&bytes, &name, source, &extension, MAX_IMAGE_EDGE),
    }
}

pub(super) fn prepare_video(source: &Path) -> Result<Prepared> {
    let length = asterune_platform::fs::metadata(source)
        .with_context(|| {
            tr!(
                "materials.errors.unable_read_file",
                file = source.display().to_string()
            )
        })?
        .len();
    if length > AssetKind::Video.max_bytes() {
        bail!(
            "{}",
            tr!(
                "assets.errors.file_too_large_kind",
                file = source_name(source),
                megabytes = AssetKind::Video.max_bytes() / (1024 * 1024)
            )
        );
    }
    let info = asterune_video::probe(source).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "assets.import.video_unplayable",
                file = source_name(source),
                error = error.to_string()
            )
        )
    })?;
    if !info.duration.is_finite() || info.duration <= 0.0 {
        bail!(
            "{}",
            tr!("assets.import.video_empty", file = source_name(source))
        );
    }
    let name = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let extension = AssetKind::Video
        .extensions()
        .iter()
        .copied()
        .find(|known| *known == extension)
        .unwrap_or(match info.format {
            "WebM" => "webm",
            "Matroska" => "mkv",
            _ => "mp4",
        });
    let codecs = [info.video_codec.clone(), info.audio_codec.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" + ");
    let mut notes = info.warnings.clone();
    if info.audio_codec.is_none() {
        notes.push(tr!("assets.import.video_silent"));
    }
    Ok(Prepared {
        kind: AssetKind::Video,
        format: format!("{} ({codecs})", info.format),
        extension,
        bytes: Vec::new(),
        source_bytes: length,
        suggested_name: assets::sanitize_name(&name),
        source: source_name(source),
        size: (info.width > 0).then_some((info.width, info.height)),
        original_size: None,
        seconds: Some(info.duration),
        channels: info.audio.map(|audio| u16::from(audio.channels)),
        sample_rate: info.audio.map(|audio| audio.sample_rate),
        notes,
        copy_from: Some(source.to_path_buf()),
    })
}

pub(super) fn prepare_kept_image(
    bytes: Vec<u8>,
    name: &str,
    source: &Path,
    extension: &str,
) -> Result<Prepared> {
    if bytes.len() as u64 > AssetKind::Image.max_bytes() {
        bail!(
            "{}",
            tr!(
                "assets.errors.file_too_large_kind",
                file = source_name(source),
                megabytes = AssetKind::Image.max_bytes() / (1024 * 1024)
            )
        );
    }
    let failed = || {
        tr!(
            "materials.errors.failed_import_file",
            file = source_name(source)
        )
    };
    asterune_project_assets::probe_image_bytes(&bytes).with_context(failed)?;
    let (format, kept, size) = if extension == "dds" {
        let dds = asterune_texture::Dds::parse(&bytes)
            .map_err(|error| anyhow!("{error}"))
            .with_context(failed)?;
        (
            format!("DDS {:?}", dds.format),
            "dds",
            (dds.width, dds.height),
        )
    } else {
        let size =
            image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Hdr)
                .into_dimensions()
                .with_context(failed)?;
        ("HDR".to_owned(), "hdr", size)
    };
    Ok(Prepared {
        kind: AssetKind::Image,
        format,
        extension: kept,
        source_bytes: bytes.len() as u64,
        bytes,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: Some(size),
        original_size: None,
        seconds: None,
        channels: None,
        sample_rate: None,
        notes: Vec::new(),
        copy_from: None,
    })
}

pub(super) fn prepare_lighting(
    bytes: Vec<u8>,
    kind: AssetKind,
    name: &str,
    source: &Path,
) -> Result<Prepared> {
    if bytes.len() as u64 > kind.max_bytes() {
        bail!(
            "{}",
            tr!(
                "assets.errors.file_too_large_kind",
                file = source_name(source),
                megabytes = kind.max_bytes() / (1024 * 1024)
            )
        );
    }
    let (format, extension, notes) = match kind {
        AssetKind::LightProfile => {
            let (vertical, horizontal) =
                project_assets::probe_light_profile(&bytes).with_context(|| {
                    tr!(
                        "materials.errors.failed_import_file",
                        file = source_name(source)
                    )
                })?;
            (
                "IES".to_owned(),
                "ies",
                vec![tr!(
                    "assets.import.light_profile_angles",
                    vertical = vertical,
                    horizontal = horizontal
                )],
            )
        }
        _ => {
            let size = project_assets::probe_color_grade(&bytes).with_context(|| {
                tr!(
                    "materials.errors.failed_import_file",
                    file = source_name(source)
                )
            })?;
            (
                "Cube".to_owned(),
                "cube",
                vec![tr!("assets.import.color_grade_size", size = size)],
            )
        }
    };
    Ok(Prepared {
        kind,
        format,
        extension,
        source_bytes: bytes.len() as u64,
        bytes,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: None,
        original_size: None,
        seconds: None,
        channels: None,
        sample_rate: None,
        notes,
        copy_from: None,
    })
}

pub(super) fn prepare_font(
    bytes: Vec<u8>,
    name: &str,
    source: &Path,
    extension: &str,
) -> Result<Prepared> {
    if bytes.len() as u64 > AssetKind::Font.max_bytes() {
        bail!(
            "{}",
            tr!(
                "assets.errors.file_too_large_kind",
                file = source_name(source),
                megabytes = AssetKind::Font.max_bytes() / (1024 * 1024)
            )
        );
    }
    let weight = text_metrics::custom_font_check(&bytes)
        .map_err(|error| anyhow!("{error}"))
        .with_context(|| {
            tr!(
                "materials.errors.failed_import_file",
                file = source_name(source)
            )
        })?;
    let (format, extension) = if extension == "otf" {
        ("OpenType", "otf")
    } else {
        ("TrueType", "ttf")
    };
    Ok(Prepared {
        kind: AssetKind::Font,
        format: format.to_owned(),
        extension,
        source_bytes: bytes.len() as u64,
        bytes,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: None,
        original_size: None,
        seconds: None,
        channels: None,
        sample_rate: None,
        notes: vec![tr!("assets.import.font_weight", weight = weight)],
        copy_from: None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AudioFormat {
    Ogg,
    Mp3,
    Wav,
    Flac,
}

impl AudioFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Ogg => "ogg",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Flac => "flac",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ogg => "Ogg",
            Self::Mp3 => "MP3",
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
        }
    }
}

pub(super) fn sniff_audio(bytes: &[u8]) -> Option<AudioFormat> {
    if bytes.starts_with(b"OggS") {
        return Some(AudioFormat::Ogg);
    }
    if bytes.starts_with(b"fLaC") {
        return Some(AudioFormat::Flac);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some(AudioFormat::Wav);
    }
    if bytes.len() >= 10 && bytes.starts_with(b"ID3") {
        let size = bytes[6..10]
            .iter()
            .fold(0usize, |size, byte| (size << 7) | usize::from(byte & 0x7f));
        let after = 10 + size;
        if bytes.get(after..after + 4) == Some(b"fLaC") {
            return Some(AudioFormat::Flac);
        }
        return Some(AudioFormat::Mp3);
    }
    if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0 && bytes[1] & 0x06 == 0x02 {
        return Some(AudioFormat::Mp3);
    }
    None
}

pub(super) fn prepare_audio(
    bytes: Vec<u8>,
    format: AudioFormat,
    name: &str,
    source: &Path,
    extension: &str,
) -> Result<Prepared> {
    let source_bytes = bytes.len() as u64;
    if source_bytes > AssetKind::Audio.max_bytes() {
        bail!(
            "{}",
            tr!(
                "materials.messages.audio_file_file_exceeds_size_limit_megabytes",
                file = source_name(source),
                megabytes = source_bytes / (1024 * 1024),
                megabytes2 = AssetKind::Audio.max_bytes() / (1024 * 1024)
            )
        );
    }
    let metadata = asterune_audio::probe_bytes(&bytes).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "materials.messages.unsupported_audio_file_file_error",
                file = source_name(source),
                error = error
            )
        )
    })?;
    let seconds = match metadata.duration_seconds {
        Some(seconds) => seconds,
        None => asterune_audio::duration_of_bytes(&bytes).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    "materials.errors.unable_determine_duration_file",
                    file = source_name(source)
                )
            )
        })?,
    };
    if !seconds.is_finite() || seconds <= 0.0 {
        bail!(
            "{}",
            tr!(
                "materials.messages.no_audio_data_file",
                file = source_name(source)
            )
        );
    }
    if seconds > MAX_AUDIO_SECONDS {
        bail!(
            "{}",
            tr!(
                "materials.messages.audio_file_file_exceeds_duration_limit_seconds",
                file = source_name(source),
                seconds = format!("{:.0}", seconds / 60.0),
                value = format!("{:.0}", MAX_AUDIO_SECONDS / 60.0)
            )
        );
    }
    if bytes.len() <= FULL_DECODE_BYTES {
        asterune_audio::prepare_bytes(&bytes).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "materials.errors.failed_fully_decode_file_error",
                    file = source_name(source),
                    error = error
                )
            )
        })?;
    }
    let mut notes = Vec::new();
    if !extension.is_empty()
        && extension != format.extension()
        && !(extension == "oga" && format == AudioFormat::Ogg)
    {
        notes.push(tr!(
            "assets.import.detected_format",
            extension = extension,
            format = format.label(),
            format2 = format.extension()
        ));
    }
    Ok(Prepared {
        kind: AssetKind::Audio,
        format: format.label().to_owned(),
        extension: format.extension(),
        bytes,
        source_bytes,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: None,
        original_size: None,
        seconds: Some(seconds),
        channels: Some(metadata.channels),
        sample_rate: Some(metadata.sample_rate),
        notes,
        copy_from: None,
    })
}

pub(super) fn decode_source_image(
    bytes: &[u8],
    extension: &str,
) -> Result<(image::DynamicImage, &'static str)> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .with_context(|| tr!("materials.errors.unable_read_image"))?;
    if reader.format().is_none() && extension == "tga" {
        reader.set_format(image::ImageFormat::Tga);
    }
    let format = match reader.format() {
        Some(image::ImageFormat::Png) => "PNG",
        Some(image::ImageFormat::Jpeg) => "JPEG",
        Some(image::ImageFormat::WebP) => "WebP",
        Some(image::ImageFormat::Bmp) => "BMP",
        Some(image::ImageFormat::Tga) => "TGA",
        Some(image::ImageFormat::Gif) => "GIF",
        Some(other) => {
            bail!(
                "{}",
                tr!(
                    "materials.messages.unsupported_image_format_other_use_png_jpeg",
                    other = format!("{:?}", other)
                )
            )
        }
        None => bail!("{}", tr!("materials.labels.expected_image")),
    };
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|mut probe| {
            if probe.format().is_none() && extension == "tga" {
                probe.set_format(image::ImageFormat::Tga);
            }
            probe.into_dimensions().ok()
        })
        .ok_or_else(|| anyhow!("{}", tr!("materials.errors.unable_read_image_header")))?;
    if width == 0 || height == 0 {
        bail!("{}", tr!("materials.labels.image_empty"));
    }
    if u64::from(width) * u64::from(height) > assets::MAX_DECODE_PIXELS {
        bail!(
            "{}",
            tr!(
                "materials.messages.image_resolution_width_height_exceeds_import_limit",
                width = width,
                height = height
            )
        );
    }
    reader.limits(project_assets::bounded_image_limits());
    let image = reader
        .decode()
        .with_context(|| tr!("materials.errors.failed_decode_image"))?;
    Ok((image, format))
}

pub(super) fn prepare_image(
    bytes: &[u8],
    name: &str,
    source: &Path,
    extension: &str,
    max_edge: u32,
) -> Result<Prepared> {
    let (image, format) = decode_source_image(bytes, extension).with_context(|| {
        tr!(
            "materials.errors.failed_import_file",
            file = source_name(source)
        )
    })?;
    let mut notes = Vec::new();
    let original = (image.width(), image.height());
    let image = if original.0 > max_edge || original.1 > max_edge {
        let scaled = image.resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3);
        notes.push(tr!(
            "assets.import.resized_image",
            original = original.0,
            original2 = original.1,
            scaled = scaled.width(),
            scaled2 = scaled.height()
        ));
        scaled
    } else {
        image
    };
    if format == "GIF" {
        notes.push("Only the first frame of an animated GIF is kept.".to_owned());
    }
    let rgba = image.to_rgba8();
    let opaque = rgba.pixels().all(|pixel| pixel[3] == 255);
    let (encoded, stored) = if format == "JPEG" && opaque {
        let rgb = image::DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
            .encode_image(&rgb)
            .with_context(|| tr!("materials.errors.failed_re_encode_image"))?;
        (out, "jpg")
    } else {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        )
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .with_context(|| tr!("materials.errors.failed_re_encode_image"))?;
        (out, "png")
    };
    use image::ImageEncoder as _;
    if encoded.len() as u64 > AssetKind::Image.max_bytes() {
        bail!(
            "{}",
            tr!(
                "materials.messages.converted_image_file_exceeds_size_limit_megabytes",
                file = source_name(source),
                megabytes = encoded.len() / (1024 * 1024),
                megabytes2 = AssetKind::Image.max_bytes() / (1024 * 1024)
            )
        );
    }
    if !IMPORT_IMAGE_EXTENSIONS.contains(&extension) && !extension.is_empty() {
        notes.push(tr!(
            "assets.import.extension_mismatch",
            extension = extension,
            format = format
        ));
    }
    Ok(Prepared {
        kind: AssetKind::Image,
        format: format.to_owned(),
        extension: stored,
        bytes: encoded,
        source_bytes: bytes.len() as u64,
        suggested_name: assets::sanitize_name(name),
        source: source_name(source),
        size: Some((rgba.width(), rgba.height())),
        original_size: (original != (rgba.width(), rgba.height())).then_some(original),
        seconds: None,
        channels: None,
        sample_rate: None,
        notes,
        copy_from: None,
    })
}
