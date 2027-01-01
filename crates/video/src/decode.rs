#[cfg(feature = "av1")]
mod av1;
#[cfg(feature = "h264")]
mod h264;

use crate::VideoError;
use crate::media::VideoTrack;
use crate::picture::{Matrix, Picture};

pub(crate) trait VideoDecoder: Send {
    fn send(&mut self, data: &[u8], pts: f64, keyframe: bool) -> Result<(), VideoError>;
    fn receive(&mut self) -> Option<Picture>;
    fn drain(&mut self) -> Result<(), VideoError>;
    fn reset(&mut self);
}

pub(crate) fn video_decoder(track: &VideoTrack) -> Result<Box<dyn VideoDecoder>, VideoError> {
    match track.codec {
        #[cfg(feature = "av1")]
        crate::media::VideoCodec::Av1 => Ok(Box::new(av1::Av1Decoder::new(track)?)),
        #[cfg(feature = "h264")]
        crate::media::VideoCodec::H264 => Ok(Box::new(h264::H264Decoder::new(track)?)),
        ref codec => Err(VideoError::Unsupported(format!(
            "{} video is not supported; encode it as AV1 or H.264",
            codec.name()
        ))),
    }
}

pub fn supported_video_codecs() -> &'static [&'static str] {
    &[
        #[cfg(feature = "av1")]
        "AV1",
        #[cfg(feature = "h264")]
        "H.264",
    ]
}

#[cfg_attr(not(any(feature = "av1", feature = "h264")), allow(dead_code))]
pub(crate) fn resolve_color(
    track: &VideoTrack,
    stream_matrix: Option<u8>,
    stream_full_range: Option<bool>,
    width: u32,
    height: u32,
) -> (Matrix, bool) {
    let matrix = stream_matrix
        .and_then(Matrix::from_code)
        .or_else(|| track.color.matrix.and_then(Matrix::from_code))
        .unwrap_or_else(|| Matrix::guess(width, height));
    let full_range = stream_full_range
        .or(track.color.full_range)
        .unwrap_or(false);
    (matrix, full_range)
}

#[cfg_attr(not(any(feature = "av1", feature = "h264")), allow(dead_code))]
pub(crate) fn to_ticks(pts: f64) -> i64 {
    ((pts + 1000.0) * 1e6).round() as i64
}

#[cfg_attr(not(any(feature = "av1", feature = "h264")), allow(dead_code))]
pub(crate) fn from_ticks(ticks: i64) -> f64 {
    ticks as f64 / 1e6 - 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_timestamps_keep_negative_presentation_times() {
        assert_eq!(to_ticks(-0.083), 999_917_000);
        assert!((from_ticks(999_917_000) + 0.083).abs() < 1e-6);
        for pts in [0.0, 1.5, 3600.25] {
            assert!((from_ticks(to_ticks(pts)) - pts).abs() < 1e-6);
        }
    }
}
