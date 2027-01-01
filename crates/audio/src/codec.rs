use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use kira::Frame;
use kira::sound::static_sound::StaticSoundData;
#[cfg(not(target_family = "wasm"))]
type StreamingSoundData = kira::sound::streaming::StreamingSoundData<String>;
#[cfg(target_family = "wasm")]
use crate::pulled::PulledSoundData as StreamingSoundData;
use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::packet::Packet;
use symphonia::core::units::Timestamp;

pub const STREAMING_THRESHOLD_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadPolicy {
    Memory,
    Streaming,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundMetadata {
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_seconds: Option<f64>,
}

#[derive(Clone)]
pub enum PreparedSound {
    Memory(Box<StaticSoundData>),
    Streaming {
        origin: Origin,
        metadata: SoundMetadata,
    },
}

#[derive(Clone, Debug)]
pub enum Origin {
    Path(PathBuf),
    Memory(std::sync::Arc<[u8]>),
}

impl Origin {
    fn label(&self) -> String {
        match self {
            Self::Path(path) => path.display().to_string(),
            Self::Memory(_) => "in-memory sound".to_owned(),
        }
    }

    fn media(&self) -> Result<Box<dyn symphonia::core::io::MediaSource>, String> {
        Ok(match self {
            Self::Path(path) => open_file(path)?,
            Self::Memory(bytes) => Box::new(std::io::Cursor::new(SharedBytes(bytes.clone()))),
        })
    }

    pub fn decode(&self) -> Result<StaticSoundData, String> {
        match self {
            Self::Path(path) => decode_file(path),
            Self::Memory(bytes) => {
                StaticSoundData::from_cursor(std::io::Cursor::new(SharedBytes(bytes.clone())))
                    .map_err(|error| error.to_string())
            }
        }
    }
}

fn open_file(path: &Path) -> Result<Box<dyn symphonia::core::io::MediaSource>, String> {
    let failed = |error| format!("cannot open sound {}: {error}", path.display());
    #[cfg(not(target_family = "wasm"))]
    return Ok(Box::new(std::fs::File::open(path).map_err(failed)?));
    #[cfg(target_family = "wasm")]
    return Ok(Box::new(std::io::Cursor::new(
        asterune_platform::fs::read(path).map_err(failed)?,
    )));
}

fn decode_file(path: &Path) -> Result<StaticSoundData, String> {
    #[cfg(not(target_family = "wasm"))]
    let decoded = StaticSoundData::from_file(path);
    #[cfg(target_family = "wasm")]
    let decoded = StaticSoundData::from_cursor(std::io::Cursor::new(
        asterune_platform::fs::read(path).map_err(|error| error.to_string())?,
    ));
    decoded.map_err(|error| error.to_string())
}

#[derive(Clone)]
struct SharedBytes(std::sync::Arc<[u8]>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl PreparedSound {
    pub fn policy(&self) -> LoadPolicy {
        match self {
            Self::Memory(_) => LoadPolicy::Memory,
            Self::Streaming { .. } => LoadPolicy::Streaming,
        }
    }

    pub fn open_stream(&self) -> Result<StreamingSoundData, String> {
        let Self::Streaming { origin, .. } = self else {
            return Err("in-memory sounds do not have a streaming decoder".into());
        };
        Ok(StreamingSoundData::from_decoder(
            SymphoniaStreamDecoder::open(origin)?,
        ))
    }
}

pub fn load_policy(size_bytes: u64) -> LoadPolicy {
    if size_bytes >= STREAMING_THRESHOLD_BYTES {
        LoadPolicy::Streaming
    } else {
        LoadPolicy::Memory
    }
}

pub fn prepare_file(path: impl AsRef<Path>) -> Result<PreparedSound, String> {
    let path = path.as_ref();
    reject_protected_header(path)?;
    let size = asterune_platform::fs::metadata(path)
        .map_err(|error| format!("cannot stat sound {}: {error}", path.display()))?
        .len();
    match load_policy(size) {
        LoadPolicy::Memory => decode_file(path)
            .map(Box::new)
            .map(PreparedSound::Memory)
            .map_err(|error| format!("cannot decode sound {}: {error}", path.display())),
        LoadPolicy::Streaming => Ok(PreparedSound::Streaming {
            origin: Origin::Path(path.to_owned()),
            metadata: probe_file(path)?,
        }),
    }
}

pub fn prepare_bytes(bytes: &[u8]) -> Result<PreparedSound, String> {
    if is_markup_payload(bytes) {
        return Err("this is an XML document, not audio".into());
    }
    if load_policy(bytes.len() as u64) == LoadPolicy::Streaming {
        return Ok(PreparedSound::Streaming {
            metadata: probe_bytes(bytes)?,
            origin: Origin::Memory(bytes.into()),
        });
    }
    StaticSoundData::from_cursor(std::io::Cursor::new(bytes.to_vec()))
        .map(Box::new)
        .map(PreparedSound::Memory)
        .map_err(|error| format!("cannot decode in-memory sound: {error}"))
}

pub fn peaks_of_file(path: impl AsRef<Path>, buckets: usize) -> Result<Vec<f32>, String> {
    let data = match prepare_file(path)? {
        PreparedSound::Memory(data) => data,
        PreparedSound::Streaming { .. } => {
            return Err("the sound is too long to draw".into());
        }
    };
    let frames = &data.frames;
    let buckets = buckets.clamp(1, 1024);
    if frames.is_empty() {
        return Ok(vec![0.0; buckets]);
    }
    let mut peaks = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let start = bucket * frames.len() / buckets;
        let end = ((bucket + 1) * frames.len() / buckets)
            .max(start + 1)
            .min(frames.len());
        let loudest = frames[start..end]
            .iter()
            .map(|frame| frame.left.abs().max(frame.right.abs()))
            .fold(0.0f32, f32::max);
        peaks.push(loudest.min(1.0));
    }
    Ok(peaks)
}

pub fn probe_file(path: impl AsRef<Path>) -> Result<SoundMetadata, String> {
    let path = path.as_ref();
    reject_protected_header(path)?;
    probe_source(open_file(path)?, &path.display().to_string())
}

pub fn probe_bytes(bytes: &[u8]) -> Result<SoundMetadata, String> {
    if is_markup_payload(bytes) {
        return Err("this is an XML document, not audio".into());
    }
    probe_source(
        Box::new(std::io::Cursor::new(bytes.to_vec())),
        "in-memory sound",
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanarPcm {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

impl PlanarPcm {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }
}

pub fn decode_planar(bytes: &[u8]) -> Result<PlanarPcm, String> {
    if is_markup_payload(bytes) {
        return Err("this is an XML document, not audio".into());
    }
    let origin = Origin::Memory(bytes.into());
    let mut opened = open_format(&origin)?;
    let codec_params = opened
        .format
        .tracks()
        .iter()
        .find(|track| track.id == opened.track_id)
        .and_then(audio_params)
        .ok_or_else(|| "the sound has no audio track".to_owned())?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&codec_params, &Default::default())
        .map_err(|error| format!("unsupported sound codec: {error}"))?;
    let count = opened.channels.max(1);
    let mut channels: Vec<Vec<f32>> = vec![Vec::new(); count];
    loop {
        let packet = match opened.format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(error) => return Err(format!("cannot read the sound: {error}")),
        };
        if packet.track_id != opened.track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) => return Err(format!("cannot decode the sound: {error}")),
        };
        let width = decoded.spec().channels().count().max(1);
        let mut samples = Vec::<f32>::new();
        decoded.copy_to_vec_interleaved(&mut samples);
        for frame in samples.chunks_exact(width) {
            for (index, channel) in channels.iter_mut().enumerate() {
                channel.push(frame[index.min(width - 1)]);
            }
        }
    }
    Ok(PlanarPcm {
        sample_rate: opened.sample_rate,
        channels,
    })
}

pub fn duration_of_bytes(bytes: &[u8]) -> Option<f64> {
    if let Ok(metadata) = probe_bytes(bytes)
        && let Some(duration) = metadata.duration_seconds
    {
        return Some(duration);
    }
    match prepare_bytes(bytes) {
        Ok(PreparedSound::Memory(data)) => Some(data.duration().as_secs_f64()),
        _ => None,
    }
}

fn probe_source(
    source: Box<dyn symphonia::core::io::MediaSource>,
    label: &str,
) -> Result<SoundMetadata, String> {
    let stream = MediaSourceStream::new(source, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &Default::default(),
            stream,
            Default::default(),
            Default::default(),
        )
        .map_err(|error| format!("unsupported sound {label}: {error}"))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| format!("sound {label} has no default audio track"))?;
    let params =
        audio_params(track).ok_or_else(|| format!("sound {label} has no default audio track"))?;
    let sample_rate = params
        .sample_rate
        .ok_or_else(|| format!("sound {label} has no sample rate"))?;
    let channels = params
        .channels
        .as_ref()
        .map(|channels| channels.count() as u16)
        .unwrap_or(0);
    let advertised_frames = track.num_frames;
    let track_id = track.id;
    let actual_frames = scan_frame_count(format.as_mut(), track_id)?;
    let frames = advertised_frames.map_or(actual_frames, |frames| frames.min(actual_frames));
    let duration_seconds = (frames > 0).then_some(frames as f64 / f64::from(sample_rate));
    Ok(SoundMetadata {
        sample_rate,
        channels,
        duration_seconds,
    })
}

fn scan_frame_count(format: &mut dyn FormatReader, track_id: u32) -> Result<u64, String> {
    let mut end = 0u64;
    loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id == track_id {
                    end = end.max(packet_end(&packet));
                }
            }
            Ok(None) => break,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(error) => return Err(format!("cannot scan stream: {error}")),
        }
    }
    Ok(end)
}

fn reject_protected_header(path: &Path) -> Result<(), String> {
    use std::io::Read;
    let mut file = asterune_platform::fs::File::open(path)
        .map_err(|error| format!("cannot open sound {}: {error}", path.display()))?;
    let mut header = [0u8; 9];
    let count = file
        .read(&mut header)
        .map_err(|error| format!("cannot read sound {}: {error}", path.display()))?;
    if is_markup_payload(&header[..count]) {
        return Err("this is an XML document, not audio".into());
    }
    Ok(())
}

fn is_markup_payload(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    matches!(bytes.get(start), Some(b'<'))
        && bytes
            .get(start + 1)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'?' | b'!'))
}

pub(crate) struct SymphoniaStreamDecoder {
    origin: Origin,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    sample_rate: u32,
    channels: usize,
    num_frames: usize,
    pending_packets: VecDeque<Packet>,
}

struct OpenedFormat {
    format: Box<dyn FormatReader>,
    track_id: u32,
    sample_rate: u32,
    channels: usize,
    advertised_frames: Option<usize>,
}

impl SymphoniaStreamDecoder {
    pub(crate) fn open(origin: &Origin) -> Result<Self, String> {
        let mut scan = open_format(origin)?;
        let actual_frames = usize::try_from(scan_frame_count(scan.format.as_mut(), scan.track_id)?)
            .map_err(|_| "sound stream is too long".to_owned())?;
        let num_frames = scan
            .advertised_frames
            .map_or(actual_frames, |frames| frames.min(actual_frames));
        if num_frames == 0 {
            return Err("sound stream contains no audio frames".into());
        }

        let opened = open_format(origin)?;
        let codec_params = opened
            .format
            .tracks()
            .iter()
            .find(|track| track.id == opened.track_id)
            .and_then(audio_params)
            .ok_or_else(|| "sound stream lost its default track".to_owned())?
            .clone();
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&codec_params, &Default::default())
            .map_err(|error| format!("unsupported stream codec: {error}"))?;
        Ok(Self {
            origin: origin.clone(),
            format: opened.format,
            decoder,
            track_id: opened.track_id,
            sample_rate: opened.sample_rate,
            channels: opened.channels,
            num_frames,
            pending_packets: VecDeque::new(),
        })
    }

    fn seek_sequentially(&mut self, index: u64) -> Result<usize, String> {
        self.format = open_format(&self.origin)?.format;
        loop {
            let packet = self
                .format
                .next_packet()
                .map_err(|error| format!("stream seek failed: {error}"))?
                .ok_or_else(|| "stream seek failed: the stream ended".to_owned())?;
            if packet.track_id != self.track_id {
                continue;
            }
            let reached = packet_end(&packet) > index;
            self.pending_packets.push_back(packet);
            while self.pending_packets.len() > 1
                && self.pending_packets.front().is_some_and(|packet| {
                    packet_end(packet).saturating_add(u64::from(self.sample_rate)) < index
                })
            {
                self.pending_packets.pop_front();
            }
            if reached {
                return usize::try_from(packet_start(self.pending_packets.front().unwrap()))
                    .map_err(|_| "seek position is too large".into());
            }
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl kira::sound::streaming::Decoder for SymphoniaStreamDecoder {
    type Error = String;

    fn sample_rate(&self) -> u32 {
        self.sample_rate()
    }

    fn num_frames(&self) -> usize {
        self.num_frames()
    }

    fn decode(&mut self) -> Result<Vec<Frame>, Self::Error> {
        self.decode()
    }

    fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
        self.seek(index)
    }
}

impl SymphoniaStreamDecoder {
    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn num_frames(&self) -> usize {
        self.num_frames
    }

    pub(crate) fn decode(&mut self) -> Result<Vec<Frame>, String> {
        loop {
            let packet = self
                .pending_packets
                .pop_front()
                .map(|packet| Ok(Some(packet)))
                .unwrap_or_else(|| self.format.next_packet())
                .map_err(|error| format!("stream read failed: {error}"))?;
            let Some(packet) = packet else {
                return Err("stream read failed: the stream ended".into());
            };
            if packet.track_id != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buffer) => return frames_from_buffer(buffer, self.channels),
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(error) => return Err(format!("stream decode failed: {error}")),
            }
        }
    }

    pub(crate) fn seek(&mut self, index: usize) -> Result<usize, String> {
        self.format = open_format(&self.origin)?.format;
        self.pending_packets.clear();
        self.decoder.reset();
        if index == 0 {
            return Ok(0);
        }
        let seeked = match self.format.seek(
            SeekMode::Accurate,
            SeekTo::Timestamp {
                ts: Timestamp::new(i64::try_from(index).unwrap_or(i64::MAX)),
                track_id: self.track_id,
            },
        ) {
            Ok(seeked) => seeked,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                return self.seek_sequentially(index as u64);
            }
            Err(error) => return Err(format!("stream seek failed: {error}")),
        };
        usize::try_from(seeked.actual_ts.get().max(0))
            .map_err(|_| "seek position is too large".into())
    }
}

fn open_format(origin: &Origin) -> Result<OpenedFormat, String> {
    let label = origin.label();
    let stream = MediaSourceStream::new(origin.media()?, Default::default());
    let format = symphonia::default::get_probe()
        .probe(
            &Default::default(),
            stream,
            Default::default(),
            Default::default(),
        )
        .map_err(|error| format!("unsupported sound {}: {error}", label))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| format!("sound {} has no default audio track", label))?;
    let track_id = track.id;
    let params =
        audio_params(track).ok_or_else(|| format!("sound {} has no default audio track", label))?;
    let sample_rate = params
        .sample_rate
        .ok_or_else(|| format!("sound {} has no sample rate", label))?;
    let channels = params
        .channels
        .as_ref()
        .map(|channels| channels.count())
        .unwrap_or(0);
    let frames = track
        .num_frames
        .map(usize::try_from)
        .transpose()
        .map_err(|_| "sound stream is too long".to_owned())?;
    Ok(OpenedFormat {
        format,
        track_id,
        sample_rate,
        channels,
        advertised_frames: frames,
    })
}

fn audio_params(track: &Track) -> Option<&AudioCodecParameters> {
    track.codec_params.as_ref().and_then(CodecParameters::audio)
}

fn packet_start(packet: &Packet) -> u64 {
    u64::try_from(packet.pts.get()).unwrap_or(0)
}

fn packet_end(packet: &Packet) -> u64 {
    packet_start(packet).saturating_add(packet.dur.get())
}

fn frames_from_buffer(
    buffer: GenericAudioBufferRef<'_>,
    channels: usize,
) -> Result<Vec<Frame>, String> {
    if channels == 0 {
        return Err("sound stream has no channels".into());
    }
    let mut samples = Vec::<f32>::new();
    buffer.copy_to_vec_interleaved(&mut samples);
    Ok(samples
        .chunks_exact(channels)
        .map(|frame| {
            if channels == 1 {
                Frame::from_mono(frame[0])
            } else {
                Frame::new(frame[0], frame[1])
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp3_threshold_matches_reference() {
        assert_eq!(
            load_policy(STREAMING_THRESHOLD_BYTES - 1),
            LoadPolicy::Memory
        );
        assert_eq!(
            load_policy(STREAMING_THRESHOLD_BYTES),
            LoadPolicy::Streaming
        );

        let protected = asterune_testkit::scratch_path("protected-sound-test");
        asterune_platform::fs::write(&protected, b"<asterune serialized payload").unwrap();
        assert!(
            prepare_file(&protected)
                .err()
                .unwrap()
                .contains("XML document")
        );
        assert!(
            prepare_bytes(b"  <?xml version=\"1.0\"?><anything/>")
                .err()
                .unwrap()
                .contains("XML document")
        );
        let _ = asterune_platform::fs::remove_file(protected);
    }

    #[test]
    fn stream_decode_and_seek_match_memory_decode() {
        let splash = Path::new(crate::SPLASH_PATH);
        let PreparedSound::Memory(memory) = prepare_file(splash).unwrap() else {
            panic!("small splash must use the in-memory path");
        };
        let expected = &memory.frames;
        let mut stream = SymphoniaStreamDecoder::open(&Origin::Path(splash.to_owned())).unwrap();
        assert_eq!(stream.sample_rate(), 44_100);
        assert_eq!(stream.num_frames(), expected.len());
        let mut decoded = Vec::new();
        while decoded.len() < stream.num_frames() {
            decoded.extend(stream.decode().unwrap());
        }
        decoded.truncate(expected.len());
        assert!(
            decoded
                .iter()
                .zip(expected.iter())
                .all(|(a, b)| a.left == b.left)
        );

        let target = expected.len() / 2;
        let at = stream.seek(target).unwrap();
        assert!(
            at <= target && target - at < 44_100,
            "seeked to {at} for {target}"
        );
        let mut after = Vec::new();
        while after.len() < 4096 {
            after.extend(stream.decode().unwrap());
        }
        let offset = (0..=2048).find(|skip| {
            after
                .iter()
                .take(512)
                .zip(&expected[at + skip..])
                .all(|(a, b)| (a.left - b.left).abs() < 1e-4)
        });
        assert!(
            offset.is_some(),
            "frames after seeking to {at} are not the sound's"
        );
    }

    #[test]
    fn splash_decodes_in_memory() {
        let splash = Path::new(crate::SPLASH_PATH);
        let PreparedSound::Memory(sound) = prepare_file(splash).unwrap() else {
            panic!("small splash must use the in-memory path");
        };
        assert!(sound.duration().as_secs_f64() > 2.0);

        let bytes = asterune_platform::fs::read(splash).unwrap();
        let metadata = probe_bytes(&bytes).unwrap();
        assert_eq!(metadata.sample_rate, 44_100);
        assert_eq!(metadata.channels, 1);
        let duration = duration_of_bytes(&bytes).expect("library sounds must report a length");
        assert!(
            (duration - sound.duration().as_secs_f64()).abs() < 0.05,
            "in-memory length {duration} disagrees with the decoded one"
        );
    }
}
