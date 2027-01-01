use symphonia::core::audio::{ChannelLabel, Channels, Position};
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions};
use symphonia::core::packet::PacketRef;
use symphonia::core::units::{Duration, Timestamp};

use crate::media::{AudioCodec, AudioTrack};
use crate::{AudioFormat, VideoError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Speaker {
    Left,
    Right,
    Centre,
    Lfe,
    SurroundLeft,
    SurroundRight,
    SurroundCentre,
}

fn stereo_weights(speakers: &[Speaker]) -> Vec<(f32, f32)> {
    const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let mut weights: Vec<(f32, f32)> = speakers
        .iter()
        .map(|speaker| match speaker {
            Speaker::Left => (1.0, 0.0),
            Speaker::Right => (0.0, 1.0),
            Speaker::Centre => (SIDE, SIDE),
            Speaker::Lfe => (0.0, 0.0),
            Speaker::SurroundLeft => (SIDE, 0.0),
            Speaker::SurroundRight => (0.0, SIDE),
            Speaker::SurroundCentre => (0.5, 0.5),
        })
        .collect();
    let total: f32 = weights.iter().map(|(left, _)| left).sum::<f32>().max(1.0);
    weights
        .iter_mut()
        .for_each(|(left, right)| (*left, *right) = (*left / total, *right / total));
    weights
}

#[cfg_attr(not(feature = "opus"), allow(dead_code))]
fn vorbis_order(channels: usize) -> Vec<Speaker> {
    use Speaker::*;
    match channels {
        1 => vec![Centre],
        2 => vec![Left, Right],
        3 => vec![Left, Centre, Right],
        4 => vec![Left, Right, SurroundLeft, SurroundRight],
        5 => vec![Left, Centre, Right, SurroundLeft, SurroundRight],
        6 => vec![Left, Centre, Right, SurroundLeft, SurroundRight, Lfe],
        7 => vec![
            Left,
            Centre,
            Right,
            SurroundLeft,
            SurroundRight,
            SurroundCentre,
            Lfe,
        ],
        _ => {
            let mut order = vec![
                Left,
                Centre,
                Right,
                SurroundLeft,
                SurroundRight,
                SurroundLeft,
                SurroundRight,
                Lfe,
            ];
            order.resize(channels, Centre);
            order
        }
    }
}

fn wave_order(channels: usize) -> Vec<Speaker> {
    use Speaker::*;
    let order = [
        Left,
        Right,
        Centre,
        Lfe,
        SurroundLeft,
        SurroundRight,
        Left,
        Right,
        SurroundCentre,
        SurroundLeft,
        SurroundRight,
    ];
    (0..channels)
        .map(|index| order.get(index).copied().unwrap_or(Centre))
        .collect()
}

fn symphonia_speakers(channels: &Channels) -> Vec<Speaker> {
    match channels {
        Channels::Positioned(positions) => positions.iter().map(speaker_at).collect(),
        Channels::Custom(labels) => labels
            .iter()
            .map(|label| match label {
                ChannelLabel::Positioned(position) => speaker_at(*position),
                _ => Speaker::Centre,
            })
            .collect(),
        other => wave_order(other.count()),
    }
}

fn speaker_at(position: Position) -> Speaker {
    use Speaker::*;
    match position {
        Position::FRONT_LEFT | Position::FRONT_LEFT_CENTER | Position::FRONT_LEFT_WIDE => Left,
        Position::FRONT_RIGHT | Position::FRONT_RIGHT_CENTER | Position::FRONT_RIGHT_WIDE => Right,
        Position::FRONT_CENTER => Centre,
        Position::LFE1 | Position::LFE2 => Lfe,
        Position::REAR_LEFT | Position::SIDE_LEFT => SurroundLeft,
        Position::REAR_RIGHT | Position::SIDE_RIGHT => SurroundRight,
        Position::REAR_CENTER => SurroundCentre,
        _ => Centre,
    }
}

fn fold(samples: &[f32], speakers: &[Speaker], gain: f32, out: &mut Vec<f32>) {
    let channels = speakers.len().max(1);
    match channels {
        1 | 2 => out.extend(samples.iter().map(|sample| sample * gain)),
        _ => {
            let weights = stereo_weights(speakers);
            for frame in samples.chunks_exact(channels) {
                let (mut left, mut right) = (0.0, 0.0);
                for (sample, (wl, wr)) in frame.iter().zip(&weights) {
                    left += sample * wl;
                    right += sample * wr;
                }
                out.push(left * gain);
                out.push(right * gain);
            }
        }
    }
}

enum Inner {
    Symphonia {
        decoder: Box<dyn symphonia::core::codecs::audio::AudioDecoder>,
        samples: Vec<f32>,
    },
    Pcm {
        bits: u16,
        float: bool,
        big_endian: bool,
        speakers: Vec<Speaker>,
    },
    #[cfg(feature = "opus")]
    Opus(opus::Opus),
}

pub(crate) struct AudioDecoder {
    inner: Inner,
    #[cfg_attr(not(feature = "opus"), allow(dead_code))]
    track: AudioTrack,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
}

impl AudioDecoder {
    pub(crate) fn format(&self) -> AudioFormat {
        AudioFormat {
            sample_rate: self.sample_rate,
            channels: self.channels,
        }
    }

    pub(crate) fn new(track: &AudioTrack) -> Result<Self, VideoError> {
        let source_channels = usize::from(track.channels.max(1));
        let output_channels = |count: usize| if count == 1 { 1 } else { 2 };
        let (inner, sample_rate, channels) = match &track.codec {
            AudioCodec::Aac | AudioCodec::Vorbis | AudioCodec::Mp3 | AudioCodec::Flac => {
                let decoder = symphonia_decoder(track)?;
                let params = decoder.codec_params();
                let rate = params.sample_rate.unwrap_or(track.sample_rate);
                let count = params
                    .channels
                    .as_ref()
                    .map_or(source_channels, Channels::count);
                (
                    Inner::Symphonia {
                        decoder,
                        samples: Vec::new(),
                    },
                    rate,
                    output_channels(count),
                )
            }
            AudioCodec::Pcm { bits, big_endian } | AudioCodec::PcmFloat { bits, big_endian } => {
                let float = matches!(track.codec, AudioCodec::PcmFloat { .. });
                let valid = if float {
                    matches!(bits, 32 | 64)
                } else {
                    matches!(bits, 8 | 16 | 24 | 32)
                };
                if !valid {
                    return Err(VideoError::Unsupported(format!(
                        "{bits}-bit PCM sound is not supported"
                    )));
                }
                (
                    Inner::Pcm {
                        bits: *bits,
                        float,
                        big_endian: *big_endian,
                        speakers: wave_order(source_channels),
                    },
                    track.sample_rate,
                    output_channels(source_channels),
                )
            }
            #[cfg(feature = "opus")]
            AudioCodec::Opus => {
                let decoder = opus::Opus::new(&track.config, track.channels)?;
                let channels = output_channels(decoder.channels());
                (Inner::Opus(decoder), 48_000, channels)
            }
            codec => {
                return Err(VideoError::Unsupported(format!(
                    "{} sound is not supported",
                    codec.name()
                )));
            }
        };
        if !(8_000..=192_000).contains(&sample_rate) {
            return Err(VideoError::Unsupported(format!(
                "sound at {sample_rate} Hz is not supported"
            )));
        }
        Ok(Self {
            inner,
            track: track.clone(),
            sample_rate,
            channels: channels as u8,
        })
    }

    pub(crate) fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), VideoError> {
        match &mut self.inner {
            Inner::Symphonia { decoder, samples } => {
                let packet = PacketRef::new(0, Timestamp::new(0), Duration::new(0), data);
                let decoded = match decoder.decode_ref(&packet) {
                    Ok(decoded) => decoded,
                    Err(symphonia::core::errors::Error::DecodeError(_)) => return Ok(()),
                    Err(error) => return Err(VideoError::Decode(error.to_string())),
                };
                if decoded.frames() == 0 {
                    return Ok(());
                }
                let speakers = symphonia_speakers(decoded.spec().channels());
                decoded.copy_to_vec_interleaved(samples);
                fold(samples, &speakers, 1.0, out);
            }
            Inner::Pcm {
                bits,
                float,
                big_endian,
                speakers,
            } => {
                let width = usize::from(*bits / 8);
                let samples: Vec<f32> = data
                    .chunks_exact(width)
                    .map(|bytes| pcm_sample(bytes, *float, *big_endian))
                    .collect();
                let usable = samples.len() / speakers.len().max(1) * speakers.len().max(1);
                fold(&samples[..usable], speakers, 1.0, out);
            }
            #[cfg(feature = "opus")]
            Inner::Opus(decoder) => decoder.decode(data, out)?,
        }
        Ok(())
    }

    pub(crate) fn reset(&mut self) {
        match &mut self.inner {
            Inner::Symphonia { decoder, .. } => decoder.reset(),
            Inner::Pcm { .. } => {}
            #[cfg(feature = "opus")]
            Inner::Opus(decoder) => {
                if let Ok(fresh) = opus::Opus::new(&self.track.config, self.track.channels) {
                    *decoder = fresh;
                }
            }
        }
    }
}

fn pcm_sample(bytes: &[u8], float: bool, big_endian: bool) -> f32 {
    let mut ordered = [0u8; 8];
    let width = bytes.len().min(8);
    for (index, byte) in bytes.iter().take(width).enumerate() {
        let at = if big_endian { width - 1 - index } else { index };
        ordered[at] = *byte;
    }
    match (float, width) {
        (true, 4) => f32::from_le_bytes([ordered[0], ordered[1], ordered[2], ordered[3]]),
        (true, _) => f64::from_le_bytes(ordered) as f32,
        (false, 1) => (f32::from(ordered[0]) - 128.0) / 128.0,
        (false, 2) => f32::from(i16::from_le_bytes([ordered[0], ordered[1]])) / 32768.0,
        (false, 3) => {
            let value = i32::from_le_bytes([0, ordered[0], ordered[1], ordered[2]]) >> 8;
            value as f32 / 8_388_608.0
        }
        (false, _) => {
            i32::from_le_bytes([ordered[0], ordered[1], ordered[2], ordered[3]]) as f32
                / 2_147_483_648.0
        }
    }
}

fn symphonia_decoder(
    track: &AudioTrack,
) -> Result<Box<dyn symphonia::core::codecs::audio::AudioDecoder>, VideoError> {
    let mut params = AudioCodecParameters::new();
    params.with_sample_rate(track.sample_rate);
    let extra = match track.codec {
        AudioCodec::Aac => {
            params.for_codec(CODEC_ID_AAC);
            (!track.config.is_empty()).then(|| track.config.clone())
        }
        AudioCodec::Mp3 => {
            params.for_codec(CODEC_ID_MP3);
            None
        }
        AudioCodec::Vorbis => {
            params.for_codec(CODEC_ID_VORBIS);
            let headers = asterune_media::split_xiph_headers(&track.config)
                .filter(|headers| headers.len() == 3)
                .ok_or_else(|| VideoError::Malformed("the Vorbis headers are missing".into()))?;
            Some([headers[0], headers[2]].concat())
        }
        AudioCodec::Flac => {
            params.for_codec(CODEC_ID_FLAC);
            Some(flac_stream_info(&track.config).ok_or_else(|| {
                VideoError::Malformed("the FLAC stream information is missing".into())
            })?)
        }
        _ => unreachable!("only symphonia's codecs come here"),
    };
    if let Some(extra) = extra {
        params.with_extra_data(extra.into_boxed_slice());
    }
    let channels = match track.channels {
        1 => Some(Channels::Positioned(Position::FRONT_CENTER)),
        2 => Some(Channels::Positioned(
            Position::FRONT_LEFT | Position::FRONT_RIGHT,
        )),
        _ => None,
    };
    if let Some(channels) = channels {
        params.with_channels(channels);
    }
    symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|error| VideoError::Unsupported(format!("{} sound: {error}", track.codec.name())))
}

fn flac_stream_info(config: &[u8]) -> Option<Vec<u8>> {
    let blocks = config.strip_prefix(b"fLaC").unwrap_or(config);
    if blocks.len() >= 4 + 34 && blocks[0] & 0x7F == 0 {
        return Some(blocks[4..4 + 34].to_vec());
    }
    (blocks.len() == 34).then(|| blocks.to_vec())
}

#[cfg(feature = "opus")]
mod opus {
    use opusic_sys::{
        OPUS_OK, OpusDecoder, OpusMSDecoder, opus_decode_float, opus_decoder_create,
        opus_decoder_destroy, opus_multistream_decode_float, opus_multistream_decoder_create,
        opus_multistream_decoder_destroy,
    };

    use super::{Speaker, fold, vorbis_order};
    use crate::VideoError;

    const MAX_FRAME: usize = 5760;

    enum Handle {
        Single(*mut OpusDecoder),
        Multi(*mut OpusMSDecoder),
    }

    pub(super) struct Opus {
        handle: Handle,
        speakers: Vec<Speaker>,
        gain: f32,
        scratch: Vec<f32>,
    }

    // libopus decoder state is plain memory, used from one thread at a time.
    unsafe impl Send for Opus {}

    impl Opus {
        pub(super) fn new(head: &[u8], channels: u16) -> Result<Self, VideoError> {
            let valid_head = head.len() >= 19 && head.starts_with(b"OpusHead");
            let count = if valid_head {
                usize::from(head[9])
            } else {
                usize::from(channels)
            }
            .clamp(1, 255);
            let gain_q8 = if valid_head {
                i16::from_le_bytes([head[16], head[17]])
            } else {
                0
            };
            let family = if valid_head { head[18] } else { 0 };
            let mut error = 0;
            let handle = if family == 0 {
                if count > 2 {
                    return Err(VideoError::Malformed(
                        "an Opus stream says it has more than two channels without a mapping"
                            .into(),
                    ));
                }
                // SAFETY: creates a decoder; `error` receives the status.
                let decoder = unsafe { opus_decoder_create(48_000, count as i32, &raw mut error) };
                if decoder.is_null() || error != OPUS_OK {
                    return Err(VideoError::Decode("the Opus decoder did not start".into()));
                }
                Handle::Single(decoder)
            } else {
                let streams = head.get(19).copied().unwrap_or(0);
                let coupled = head.get(20).copied().unwrap_or(0);
                let mapping = head.get(21..21 + count).ok_or_else(|| {
                    VideoError::Malformed("the Opus channel mapping is cut".into())
                })?;
                // SAFETY: `mapping` holds `count` bytes as libopus requires.
                let decoder = unsafe {
                    opus_multistream_decoder_create(
                        48_000,
                        count as i32,
                        i32::from(streams),
                        i32::from(coupled),
                        mapping.as_ptr(),
                        &raw mut error,
                    )
                };
                if decoder.is_null() || error != OPUS_OK {
                    return Err(VideoError::Decode("the Opus decoder did not start".into()));
                }
                Handle::Multi(decoder)
            };
            let speakers = if count <= 2 {
                if count == 1 {
                    vec![Speaker::Centre]
                } else {
                    vec![Speaker::Left, Speaker::Right]
                }
            } else {
                vorbis_order(count)
            };
            Ok(Self {
                handle,
                speakers,
                gain: 10f32.powf(f32::from(gain_q8) / (20.0 * 256.0)),
                scratch: vec![0.0; MAX_FRAME * count],
            })
        }

        pub(super) fn channels(&self) -> usize {
            self.speakers.len()
        }

        pub(super) fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), VideoError> {
            if data.is_empty() {
                return Ok(());
            }
            // SAFETY: `scratch` holds MAX_FRAME frames of every channel.
            let frames = unsafe {
                match self.handle {
                    Handle::Single(decoder) => opus_decode_float(
                        decoder,
                        data.as_ptr(),
                        data.len() as i32,
                        self.scratch.as_mut_ptr(),
                        MAX_FRAME as i32,
                        0,
                    ),
                    Handle::Multi(decoder) => opus_multistream_decode_float(
                        decoder,
                        data.as_ptr(),
                        data.len() as i32,
                        self.scratch.as_mut_ptr(),
                        MAX_FRAME as i32,
                        0,
                    ),
                }
            };
            if frames > 0 {
                let samples = frames as usize * self.speakers.len();
                fold(&self.scratch[..samples], &self.speakers, self.gain, out);
            }
            Ok(())
        }
    }

    impl Drop for Opus {
        fn drop(&mut self) {
            // SAFETY: destroys the decoder `new` created, once.
            unsafe {
                match self.handle {
                    Handle::Single(decoder) => opus_decoder_destroy(decoder),
                    Handle::Multi(decoder) => opus_multistream_decoder_destroy(decoder),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surround_folds_to_stereo_without_lfe() {
        let speakers = vorbis_order(6);
        let mut out = Vec::new();
        fold(&[0.0, 0.0, 0.0, 0.0, 0.0, 1.0], &speakers, 1.0, &mut out);
        assert_eq!(out, vec![0.0, 0.0]);
        out.clear();
        fold(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], &speakers, 1.0, &mut out);
        assert!(out[0] > 0.3 && out[1] == 0.0, "{out:?}");
    }

    #[test]
    fn pcm_samples_read_in_every_width() {
        assert_eq!(pcm_sample(&[0x00, 0x80], false, false), -1.0);
        assert_eq!(pcm_sample(&[0x80, 0x00], false, true), -1.0);
        assert!((pcm_sample(&[0xFF, 0xFF, 0x7F], false, false) - 1.0).abs() < 1e-6);
        assert_eq!(pcm_sample(&0.5f32.to_le_bytes(), true, false), 0.5);
        assert_eq!(pcm_sample(&[128], false, false), 0.0);
    }

    #[test]
    fn flac_configurations_yield_stream_info() {
        let mut matroska = b"fLaC".to_vec();
        matroska.extend_from_slice(&[0x80, 0, 0, 34]);
        matroska.extend_from_slice(&[7; 34]);
        assert_eq!(flac_stream_info(&matroska), Some(vec![7; 34]));
        assert_eq!(flac_stream_info(&[1, 2]), None);
    }
}
