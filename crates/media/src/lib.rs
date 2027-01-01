pub mod media;
mod mkv;
mod mp4;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use media::{AudioCodec, ColorHints, Media, Sample, Track, VideoCodec};
#[doc(hidden)]
pub use mkv::split_xiph_headers;

pub trait ReadSeek: std::io::Read + std::io::Seek + Send {}

impl<T: std::io::Read + std::io::Seek + Send> ReadSeek for T {}

type Opener = dyn Fn() -> std::io::Result<(Box<dyn ReadSeek>, u64)> + Send + Sync;

#[derive(Clone)]
pub enum Source {
    Path(PathBuf),
    Stream(Arc<Opener>),
}

impl Source {
    pub fn stream(
        open: impl Fn() -> std::io::Result<(Box<dyn ReadSeek>, u64)> + Send + Sync + 'static,
    ) -> Self {
        Self::Stream(Arc::new(open))
    }

    #[doc(hidden)]
    pub fn open(&self) -> Result<(Box<dyn ReadSeek>, u64), VideoError> {
        match self {
            Self::Path(path) => {
                let file =
                    std::fs::File::open(path).map_err(|error| VideoError::Io(error.to_string()))?;
                let length = file
                    .metadata()
                    .map_err(|error| VideoError::Io(error.to_string()))?
                    .len();
                Ok((Box::new(file), length))
            }
            Self::Stream(open) => open().map_err(|error| VideoError::Io(error.to_string())),
        }
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(path) => write!(f, "Source::Path({})", path.display()),
            Self::Stream(_) => write!(f, "Source::Stream"),
        }
    }
}

impl From<PathBuf> for Source {
    fn from(path: PathBuf) -> Self {
        Self::Path(path)
    }
}

impl From<&Path> for Source {
    fn from(path: &Path) -> Self {
        Self::Path(path.to_path_buf())
    }
}

impl From<&PathBuf> for Source {
    fn from(path: &PathBuf) -> Self {
        Self::Path(path.clone())
    }
}

pub const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VideoError {
    Io(String),
    Malformed(String),
    Unsupported(String),
    Decode(String),
}

impl std::fmt::Display for VideoError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) => write!(formatter, "could not read the video: {message}"),
            Self::Malformed(message) => write!(formatter, "the video is damaged: {message}"),
            Self::Unsupported(message) => formatter.write_str(message),
            Self::Decode(message) => write!(formatter, "the video did not decode: {message}"),
        }
    }
}

impl std::error::Error for VideoError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub format: &'static str,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f64,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio: Option<AudioFormat>,
    pub warnings: Vec<String>,
}

impl VideoInfo {
    #[doc(hidden)]
    pub fn describe(media: &Media, audio: Option<AudioFormat>, warnings: Vec<String>) -> Self {
        let (width, height, frame_rate) = media.video.as_ref().map_or((0, 0, 0.0), |track| {
            let count = track.samples.len();
            let end = track.end();
            let start = track
                .samples
                .iter()
                .map(|sample| sample.pts)
                .fold(f64::INFINITY, f64::min);
            let span = end - start;
            let rate = if count > 0 && span > 0.0 {
                count as f64 / span
            } else {
                0.0
            };
            (track.info.width, track.info.height, rate)
        });
        Self {
            format: media.format,
            duration: media.duration,
            width,
            height,
            frame_rate,
            video_codec: media
                .video
                .as_ref()
                .map(|track| track.info.codec.name().to_string()),
            audio_codec: media
                .audio
                .as_ref()
                .map(|track| track.info.codec.name().to_string()),
            audio,
            warnings,
        }
    }
}

pub fn inspect(source: impl Into<Source>) -> Result<VideoInfo, VideoError> {
    Ok(VideoInfo::describe(
        &Media::open_source(&source.into())?,
        None,
        Vec::new(),
    ))
}
