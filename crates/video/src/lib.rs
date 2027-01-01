mod audio;
mod decode;
mod picture;
mod player;

use asterune_media::media;

pub use asterune_media::{
    AudioCodec, AudioFormat, ColorHints, EXTENSIONS, Media, ReadSeek, Sample, Source, Track,
    VideoCodec, VideoError, VideoInfo, inspect,
};
pub use decode::supported_video_codecs;
pub use picture::{ChromaLayout, Frame, Matrix, Picture, Plane};
pub use player::{AudioSink, MAX_FRAME_SIDE, PlayerState, Status, VideoPlayer, output_size};

pub fn probe(source: impl Into<Source>) -> Result<VideoInfo, VideoError> {
    let source = source.into();
    let media = Media::open_source(&source)?;
    if let Some(track) = &media.video {
        first_picture(&source, track)?;
    }
    let mut warnings = Vec::new();
    let audio = match &media.audio {
        Some(track) => match audio::AudioDecoder::new(&track.info) {
            Ok(decoder) => Some(decoder),
            Err(error) if media.video.is_some() => {
                warnings.push(format!("plays without sound: {error}"));
                None
            }
            Err(error) => return Err(error),
        },
        None => None,
    };
    Ok(VideoInfo::describe(
        &media,
        audio.as_ref().map(audio::AudioDecoder::format),
        warnings,
    ))
}

fn first_picture(source: &Source, track: &Track<media::VideoTrack>) -> Result<(), VideoError> {
    const PATIENCE: usize = 48;
    let mut decoder = decode::video_decoder(&track.info)?;
    let (mut file, _) = source.open()?;
    let start = track.keyframe_before(f64::NEG_INFINITY);
    let mut last_error = None;
    for sample in track.samples.iter().skip(start).take(PATIENCE) {
        let data = media::read_sample(&mut file, sample)?;
        if let Err(error) = decoder.send(&data, sample.pts, sample.keyframe) {
            last_error = Some(error);
        }
        if decoder.receive().is_some() {
            return Ok(());
        }
    }
    decoder.drain()?;
    if decoder.receive().is_some() {
        return Ok(());
    }
    Err(last_error.unwrap_or_else(|| {
        VideoError::Decode(format!(
            "no {} picture decoded from the start of the file",
            track.info.codec.name()
        ))
    }))
}

pub fn still(source: impl Into<Source>, time: f64, max_side: u32) -> Result<Frame, VideoError> {
    let source = source.into();
    let media = Media::open_source(&source)?;
    let track = media
        .video
        .as_ref()
        .ok_or_else(|| VideoError::Unsupported("the file has no pictures".into()))?;
    let mut decoder = decode::video_decoder(&track.info)?;
    let (mut file, _) = source.open()?;
    let time = time.clamp(0.0, (media.duration - 1e-3).max(0.0));
    let mut best: Option<Picture> = None;
    let mut passed = false;
    let consider = |picture: Picture, best: &mut Option<Picture>, passed: &mut bool| {
        if picture.pts <= time + 1e-4 || best.is_none() {
            *best = Some(picture);
        } else {
            *passed = true;
        }
    };
    for sample in &track.samples[track.keyframe_before(time)..] {
        let data = media::read_sample(&mut file, sample)?;
        decoder.send(&data, sample.pts, sample.keyframe)?;
        while let Some(picture) = decoder.receive() {
            consider(picture, &mut best, &mut passed);
        }
        if passed {
            break;
        }
    }
    if !passed {
        decoder.drain()?;
        while let Some(picture) = decoder.receive() {
            consider(picture, &mut best, &mut passed);
        }
    }
    let picture =
        best.ok_or_else(|| VideoError::Decode("no picture decoded at that time".into()))?;
    let side = max_side.clamp(1, MAX_FRAME_SIDE);
    let scale = (side as f32 / picture.width.max(picture.height).max(1) as f32).min(1.0);
    let width = ((picture.width as f32 * scale).round() as u32).max(1);
    let height = ((picture.height as f32 * scale).round() as u32).max(1);
    Ok(picture.to_rgba(width, height))
}

#[cfg(all(test, feature = "av1", feature = "h264", feature = "opus"))]
mod tests;
