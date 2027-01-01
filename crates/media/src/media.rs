use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::{VideoError, mkv, mp4};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VideoCodec {
    Av1,
    H264,
    Hevc,
    Vp8,
    Vp9,
    Other(String),
}

impl VideoCodec {
    pub fn name(&self) -> &str {
        match self {
            Self::Av1 => "AV1",
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Vp8 => "VP8",
            Self::Vp9 => "VP9",
            Self::Other(name) => name,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioCodec {
    Aac,
    Opus,
    Vorbis,
    Mp3,
    Flac,
    Pcm { bits: u16, big_endian: bool },
    PcmFloat { bits: u16, big_endian: bool },
    Other(String),
}

impl AudioCodec {
    pub fn name(&self) -> &str {
        match self {
            Self::Aac => "AAC",
            Self::Opus => "Opus",
            Self::Vorbis => "Vorbis",
            Self::Mp3 => "MP3",
            Self::Flac => "FLAC",
            Self::Pcm { .. } | Self::PcmFloat { .. } => "PCM",
            Self::Other(name) => name,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ColorHints {
    pub matrix: Option<u8>,
    pub full_range: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoTrack {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub config: Vec<u8>,
    pub color: ColorHints,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioTrack {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u16,
    pub config: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub offset: u64,
    pub size: u32,
    pub pts: f64,
    pub duration: f64,
    pub keyframe: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track<T> {
    pub info: T,
    pub samples: Vec<Sample>,
}

impl<T> Track<T> {
    pub fn end(&self) -> f64 {
        self.samples
            .iter()
            .map(|sample| sample.pts + sample.duration)
            .fold(0.0, f64::max)
    }

    pub fn keyframe_before(&self, time: f64) -> usize {
        let mut best: Option<(usize, f64)> = None;
        for (index, sample) in self.samples.iter().enumerate() {
            if !sample.keyframe || sample.pts > time + 1e-6 {
                continue;
            }
            if best.is_none_or(|(_, pts)| sample.pts >= pts) {
                best = Some((index, sample.pts));
            }
        }
        best.map_or(0, |(index, _)| index)
    }

    pub fn sample_before(&self, time: f64) -> usize {
        let after = self
            .samples
            .partition_point(|sample| sample.pts <= time + 1e-6);
        after.saturating_sub(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub format: &'static str,
    pub duration: f64,
    pub video: Option<Track<VideoTrack>>,
    pub audio: Option<Track<AudioTrack>>,
}

impl Media {
    pub fn open(path: &Path) -> Result<Self, VideoError> {
        let mut file = File::open(path).map_err(|error| VideoError::Io(error.to_string()))?;
        let length = file
            .metadata()
            .map_err(|error| VideoError::Io(error.to_string()))?
            .len();
        Self::read(&mut file, length)
    }

    pub fn open_source(source: &crate::Source) -> Result<Self, VideoError> {
        let (mut reader, length) = source.open()?;
        Self::read(&mut reader, length)
    }

    pub fn read<R: Read + Seek>(reader: &mut R, length: u64) -> Result<Self, VideoError> {
        let mut head = [0u8; 12];
        let read = read_up_to(reader, &mut head)?;
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|error| VideoError::Io(error.to_string()))?;
        let head = &head[..read];
        let mut media = if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            mkv::read(reader, length)?
        } else if head.len() >= 8
            && matches!(
                &head[4..8],
                b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"pnot" | b"styp"
            )
        {
            mp4::read(reader, length)?
        } else {
            return Err(VideoError::Unsupported(
                "not a video file Asterune reads (MP4, MOV, WebM or MKV)".into(),
            ));
        };
        media.normalize();
        if media.video.is_none() && media.audio.is_none() {
            return Err(VideoError::Malformed(
                "the file has no video or sound".into(),
            ));
        }
        Ok(media)
    }

    fn normalize(&mut self) {
        if let Some(track) = &mut self.video
            && track.samples.is_empty()
        {
            self.video = None;
        }
        if let Some(track) = &mut self.audio
            && track.samples.is_empty()
        {
            self.audio = None;
        }
        let start = self
            .video
            .iter()
            .flat_map(|track| track.samples.iter())
            .chain(self.audio.iter().flat_map(|track| track.samples.iter()))
            .map(|sample| sample.pts)
            .fold(f64::INFINITY, f64::min);
        if start.is_finite() && start.abs() > 0.5 {
            for track in self.video.iter_mut().map(|track| &mut track.samples) {
                track.iter_mut().for_each(|sample| sample.pts -= start);
            }
            for track in self.audio.iter_mut().map(|track| &mut track.samples) {
                track.iter_mut().for_each(|sample| sample.pts -= start);
            }
        }
        if let Some(track) = &mut self.video {
            fill_durations(&mut track.samples);
        }
        let end = self
            .video
            .as_ref()
            .map(Track::end)
            .into_iter()
            .chain(self.audio.as_ref().map(Track::end))
            .fold(0.0, f64::max);
        if end > 0.0 && (self.duration <= 0.0 || !self.duration.is_finite()) {
            self.duration = end;
        }
        self.duration = self.duration.max(0.0);
    }
}

fn fill_durations(samples: &mut [Sample]) {
    if samples.iter().all(|sample| sample.duration > 0.0) {
        return;
    }
    let mut order: Vec<usize> = (0..samples.len()).collect();
    order.sort_by(|a, b| samples[*a].pts.total_cmp(&samples[*b].pts));
    let mut typical = 0.0;
    for pair in order.windows(2) {
        let gap = samples[pair[1]].pts - samples[pair[0]].pts;
        if samples[pair[0]].duration <= 0.0 && gap > 0.0 {
            samples[pair[0]].duration = gap;
        }
        if gap > 0.0 {
            typical = gap;
        }
    }
    if let Some(&last) = order.last()
        && samples[last].duration <= 0.0
    {
        samples[last].duration = if typical > 0.0 { typical } else { 1.0 / 30.0 };
    }
}

pub(crate) fn read_up_to<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<usize, VideoError> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(VideoError::Io(error.to_string())),
        }
    }
    Ok(filled)
}

pub fn read_sample<R: Read + Seek>(reader: &mut R, sample: &Sample) -> Result<Vec<u8>, VideoError> {
    reader
        .seek(SeekFrom::Start(sample.offset))
        .map_err(|error| VideoError::Io(error.to_string()))?;
    let mut data = vec![0u8; sample.size as usize];
    let read = read_up_to(reader, &mut data)?;
    if read != data.len() {
        return Err(VideoError::Malformed(
            "a sample runs past the end of the file".into(),
        ));
    }
    Ok(data)
}

pub(crate) struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
    pub(crate) overrun: bool,
}

impl<'a> Bytes<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            overrun: false,
        }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    pub(crate) fn rest(&self) -> &'a [u8] {
        &self.data[self.at.min(self.data.len())..]
    }

    pub(crate) fn skip(&mut self, count: usize) {
        if count > self.remaining() {
            self.overrun = true;
        }
        self.at = self.at.saturating_add(count).min(self.data.len());
    }

    pub(crate) fn take(&mut self, count: usize) -> &'a [u8] {
        let start = self.at.min(self.data.len());
        let end = start.saturating_add(count).min(self.data.len());
        if end - start < count {
            self.overrun = true;
        }
        self.at = end;
        &self.data[start..end]
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        let taken = self.take(N);
        out[..taken.len()].copy_from_slice(taken);
        out
    }

    pub(crate) fn u8(&mut self) -> u8 {
        self.array::<1>()[0]
    }

    pub(crate) fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.array())
    }

    pub(crate) fn u24(&mut self) -> u32 {
        let [a, b, c] = self.array::<3>();
        u32::from_be_bytes([0, a, b, c])
    }

    pub(crate) fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.array())
    }

    pub(crate) fn i32(&mut self) -> i32 {
        i32::from_be_bytes(self.array())
    }

    pub(crate) fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.array())
    }

    pub(crate) fn i64(&mut self) -> i64 {
        i64::from_be_bytes(self.array())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pts: f64, keyframe: bool) -> Sample {
        Sample {
            offset: 0,
            size: 1,
            pts,
            duration: 0.0,
            keyframe,
        }
    }

    #[test]
    fn keyframe_lookup_returns_latest_preceding_frame() {
        let track = Track {
            info: (),
            samples: vec![
                sample(0.0, true),
                sample(0.5, false),
                sample(1.0, true),
                sample(1.5, false),
            ],
        };
        assert_eq!(track.keyframe_before(0.9), 0);
        assert_eq!(track.keyframe_before(1.0), 2);
        assert_eq!(track.keyframe_before(5.0), 2);
        assert_eq!(track.keyframe_before(-1.0), 0);
        assert_eq!(track.sample_before(1.2), 2);
    }

    #[test]
    fn missing_durations_last_until_next_frame() {
        let mut samples = vec![sample(0.0, true), sample(0.08, false), sample(0.04, false)];
        fill_durations(&mut samples);
        assert!((samples[0].duration - 0.04).abs() < 1e-9);
        assert!((samples[2].duration - 0.04).abs() < 1e-9);
        assert!((samples[1].duration - 0.04).abs() < 1e-9);
    }

    #[test]
    fn short_reads_never_panic() {
        let mut bytes = Bytes::new(&[1, 2, 3]);
        assert_eq!(bytes.u16(), 0x0102);
        assert_eq!(bytes.u32(), 0x0300_0000);
        assert!(bytes.overrun);
        assert_eq!(bytes.take(4), &[] as &[u8]);
    }
}
