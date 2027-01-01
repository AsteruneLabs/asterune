use std::io::{BufReader, Read, Seek, SeekFrom};

use crate::VideoError;
use crate::media::{
    AudioCodec, AudioTrack, ColorHints, Media, Sample, Track, VideoCodec, VideoTrack, read_up_to,
};

const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const FLAG_ENABLED: u32 = 0xB9;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const DEFAULT_DURATION: u32 = 0x23_E383;
const CODEC_DELAY: u32 = 0x56AA;
const CONTENT_ENCODINGS: u32 = 0x6D80;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const COLOUR: u32 = 0x55B0;
const MATRIX_COEFFICIENTS: u32 = 0x55B1;
const RANGE: u32 = 0x55B9;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const OUTPUT_SAMPLING_FREQUENCY: u32 = 0x78B5;
const CHANNELS: u32 = 0x9F;
const BIT_DEPTH: u32 = 0x6264;
const CLUSTER: u32 = 0x1F43_B675;
const CLUSTER_TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const BLOCK_DURATION: u32 = 0x9B;
const REFERENCE_BLOCK: u32 = 0xFB;

const SEGMENT_CHILDREN: [u32; 8] = [
    0x114D_9B74,
    INFO,
    TRACKS,
    CLUSTER,
    0x1C53_BB6B,
    0x1043_A770,
    0x1941_A469,
    0x1254_C367,
];

const MAX_METADATA: u64 = 64 * 1024 * 1024;

struct Element {
    id: u32,
    body: u64,
    size: Option<u64>,
}

struct Reader<R> {
    inner: BufReader<R>,
    pos: u64,
    length: u64,
}

impl<R: Read + Seek> Reader<R> {
    fn seek(&mut self, at: u64) -> Result<(), VideoError> {
        if at == self.pos {
            return Ok(());
        }
        let delta = at as i128 - self.pos as i128;
        let result = match i64::try_from(delta) {
            Ok(delta) => self.inner.seek_relative(delta),
            Err(_) => self.inner.seek(SeekFrom::Start(at)).map(|_| ()),
        };
        result.map_err(|error| VideoError::Io(error.to_string()))?;
        self.pos = at;
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, VideoError> {
        let read = read_up_to(&mut self.inner, buffer)?;
        self.pos += read as u64;
        Ok(read)
    }

    fn byte(&mut self) -> Result<Option<u8>, VideoError> {
        let mut byte = [0u8];
        Ok((self.read(&mut byte)? == 1).then_some(byte[0]))
    }

    fn vint(&mut self, keep_marker: bool) -> Result<Option<(u64, bool)>, VideoError> {
        let Some(first) = self.byte()? else {
            return Ok(None);
        };
        let length = first.leading_zeros() as usize + 1;
        if length > 8 {
            return Err(VideoError::Malformed(
                "a Matroska number is too long".into(),
            ));
        }
        let mask = 0xFFu64 >> length;
        let mut value = if keep_marker {
            u64::from(first)
        } else {
            u64::from(first) & mask
        };
        let mut all_ones = u64::from(first) & mask == mask;
        for _ in 1..length {
            let Some(byte) = self.byte()? else {
                return Ok(None);
            };
            all_ones &= byte == 0xFF;
            value = (value << 8) | u64::from(byte);
        }
        Ok(Some((value, all_ones && !keep_marker)))
    }

    fn element(&mut self, at: u64) -> Result<Option<Element>, VideoError> {
        if at >= self.length {
            return Ok(None);
        }
        self.seek(at)?;
        let Some((id, _)) = self.vint(true)? else {
            return Ok(None);
        };
        let Some((size, unknown)) = self.vint(false)? else {
            return Ok(None);
        };
        Ok(Some(Element {
            id: id as u32,
            body: self.pos,
            size: (!unknown).then_some(size),
        }))
    }

    fn body(&mut self, element: &Element) -> Result<Vec<u8>, VideoError> {
        let size = element.size.unwrap_or(0);
        if size > MAX_METADATA {
            return Err(VideoError::Unsupported(
                "a Matroska header is too large".into(),
            ));
        }
        self.bytes(element.body, size as usize)
    }

    fn bytes(&mut self, at: u64, count: usize) -> Result<Vec<u8>, VideoError> {
        self.seek(at)?;
        let mut data = vec![0u8; count];
        let read = self.read(&mut data)?;
        data.truncate(read);
        Ok(data)
    }
}

fn elements(data: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        let Some((id, id_len)) = slice_vint(&data[at..], true) else {
            break;
        };
        let Some((size, size_len)) = slice_vint(&data[at + id_len..], false) else {
            break;
        };
        let body = at + id_len + size_len;
        let end = body.saturating_add(size as usize).min(data.len());
        out.push((id as u32, &data[body.min(end)..end]));
        at = end;
    }
    out
}

fn slice_vint(data: &[u8], keep_marker: bool) -> Option<(u64, usize)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 || data.len() < length {
        return None;
    }
    let mut value = if keep_marker {
        u64::from(first)
    } else {
        u64::from(first) & (0xFF >> length)
    };
    for byte in &data[1..length] {
        value = (value << 8) | u64::from(*byte);
    }
    Some((value, length))
}

fn uint(data: &[u8]) -> u64 {
    data.iter()
        .take(8)
        .fold(0u64, |value, byte| (value << 8) | u64::from(*byte))
}

fn float(data: &[u8]) -> f64 {
    match data.len() {
        4 => f64::from(f32::from_be_bytes(data.try_into().unwrap_or([0; 4]))),
        8 => f64::from_be_bytes(data.try_into().unwrap_or([0; 8])),
        _ => 0.0,
    }
}

fn find(data: &[u8], id: u32) -> Option<&[u8]> {
    elements(data)
        .into_iter()
        .find(|(found, _)| *found == id)
        .map(|(_, body)| body)
}

struct TrackEntry {
    number: u64,
    kind: u64,
    codec: String,
    private: Vec<u8>,
    default_duration: f64,
    codec_delay: f64,
    width: u32,
    height: u32,
    color: ColorHints,
    sample_rate: f64,
    channels: u16,
    bit_depth: u16,
    encoded: bool,
}

fn track_entry(data: &[u8]) -> TrackEntry {
    let mut entry = TrackEntry {
        number: 0,
        kind: 0,
        codec: String::new(),
        private: Vec::new(),
        default_duration: 0.0,
        codec_delay: 0.0,
        width: 0,
        height: 0,
        color: ColorHints::default(),
        sample_rate: 8000.0,
        channels: 1,
        bit_depth: 0,
        encoded: false,
    };
    let mut enabled = true;
    for (id, body) in elements(data) {
        match id {
            TRACK_NUMBER => entry.number = uint(body),
            TRACK_TYPE => entry.kind = uint(body),
            FLAG_ENABLED => enabled = uint(body) != 0,
            CODEC_ID => entry.codec = String::from_utf8_lossy(body).trim_end_matches('\0').into(),
            CODEC_PRIVATE => entry.private = body.to_vec(),
            DEFAULT_DURATION => entry.default_duration = uint(body) as f64 / 1e9,
            CODEC_DELAY => entry.codec_delay = uint(body) as f64 / 1e9,
            CONTENT_ENCODINGS => entry.encoded = true,
            VIDEO => {
                for (id, body) in elements(body) {
                    match id {
                        PIXEL_WIDTH => entry.width = uint(body) as u32,
                        PIXEL_HEIGHT => entry.height = uint(body) as u32,
                        COLOUR => {
                            for (id, body) in elements(body) {
                                match id {
                                    MATRIX_COEFFICIENTS => {
                                        entry.color.matrix = Some(uint(body).min(255) as u8)
                                    }
                                    RANGE => match uint(body) {
                                        1 => entry.color.full_range = Some(false),
                                        2 => entry.color.full_range = Some(true),
                                        _ => {}
                                    },
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            AUDIO => {
                let mut output_rate = None;
                for (id, body) in elements(body) {
                    match id {
                        SAMPLING_FREQUENCY => entry.sample_rate = float(body),
                        OUTPUT_SAMPLING_FREQUENCY => output_rate = Some(float(body)),
                        CHANNELS => entry.channels = uint(body).clamp(1, 64) as u16,
                        BIT_DEPTH => entry.bit_depth = uint(body).min(64) as u16,
                        _ => {}
                    }
                }
                if let Some(rate) = output_rate.filter(|rate| *rate > 0.0) {
                    entry.sample_rate = rate;
                }
            }
            _ => {}
        }
    }
    if !enabled {
        entry.kind = 0;
    }
    entry
}

fn video_codec(id: &str) -> VideoCodec {
    match id {
        "V_AV1" => VideoCodec::Av1,
        "V_MPEG4/ISO/AVC" => VideoCodec::H264,
        "V_MPEGH/ISO/HEVC" => VideoCodec::Hevc,
        "V_VP8" => VideoCodec::Vp8,
        "V_VP9" => VideoCodec::Vp9,
        other => VideoCodec::Other(other.trim_start_matches("V_").to_string()),
    }
}

fn audio_codec(entry: &TrackEntry) -> AudioCodec {
    let bits = entry.bit_depth;
    match entry.codec.as_str() {
        "A_OPUS" => AudioCodec::Opus,
        "A_VORBIS" => AudioCodec::Vorbis,
        "A_FLAC" => AudioCodec::Flac,
        "A_MPEG/L3" | "A_MPEG/L2" => AudioCodec::Mp3,
        id if id.starts_with("A_AAC") => AudioCodec::Aac,
        "A_PCM/INT/LIT" => AudioCodec::Pcm {
            bits,
            big_endian: false,
        },
        "A_PCM/INT/BIG" => AudioCodec::Pcm {
            bits,
            big_endian: true,
        },
        "A_PCM/FLOAT/IEEE" => AudioCodec::PcmFloat {
            bits,
            big_endian: false,
        },
        other => AudioCodec::Other(other.trim_start_matches("A_").to_string()),
    }
}

fn aac_config_for(entry: &TrackEntry) -> Vec<u8> {
    const RATES: [u32; 12] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
    ];
    let rate = entry.sample_rate.round() as u32;
    let index = RATES.iter().position(|r| *r == rate).unwrap_or(4) as u16;
    let object: u16 = if entry.codec.contains("MAIN") { 1 } else { 2 };
    let value = (object << 11) | (index << 7) | ((entry.channels.min(7)) << 3);
    value.to_be_bytes().to_vec()
}

struct Build {
    entry: TrackEntry,
    samples: Vec<Sample>,
}

pub(crate) fn read<R: Read + Seek>(reader: R, length: u64) -> Result<Media, VideoError> {
    let mut reader = Reader {
        inner: BufReader::with_capacity(64 * 1024, reader),
        pos: 0,
        length,
    };
    reader
        .inner
        .rewind()
        .map_err(|error| VideoError::Io(error.to_string()))?;
    let Some(header) = reader.element(0)? else {
        return Err(VideoError::Malformed("an empty Matroska file".into()));
    };
    if header.id != EBML {
        return Err(VideoError::Malformed("not a Matroska file".into()));
    }
    let doc_type = find(&reader.body(&header)?, DOC_TYPE)
        .map(|body| {
            String::from_utf8_lossy(body)
                .trim_end_matches('\0')
                .to_string()
        })
        .unwrap_or_else(|| "matroska".into());
    let format = if doc_type == "webm" {
        "WebM"
    } else {
        "Matroska"
    };
    let mut at = header.body + header.size.unwrap_or(0);
    let segment = loop {
        let Some(element) = reader.element(at)? else {
            return Err(VideoError::Malformed(
                "the file has no Matroska segment".into(),
            ));
        };
        if element.id == SEGMENT {
            break element;
        }
        at = element.body + element.size.unwrap_or(0);
    };
    let segment_end = segment
        .size
        .map_or(length, |size| (segment.body + size).min(length));

    let mut timestamp_scale = 1_000_000u64;
    let mut duration = 0.0;
    let mut tracks: Vec<Build> = Vec::new();
    let mut at = segment.body;
    while at < segment_end {
        let Some(element) = reader.element(at)? else {
            break;
        };
        match element.id {
            INFO => {
                let body = reader.body(&element)?;
                let mut raw_duration = 0.0;
                for (id, body) in elements(&body) {
                    match id {
                        TIMESTAMP_SCALE => timestamp_scale = uint(body).max(1),
                        DURATION => raw_duration = float(body),
                        _ => {}
                    }
                }
                duration = raw_duration * timestamp_scale as f64 / 1e9;
            }
            TRACKS => {
                let body = reader.body(&element)?;
                for (id, body) in elements(&body) {
                    if id == TRACK_ENTRY {
                        tracks.push(Build {
                            entry: track_entry(body),
                            samples: Vec::new(),
                        });
                    }
                }
            }
            CLUSTER => {
                let end = read_cluster(
                    &mut reader,
                    &element,
                    segment_end,
                    timestamp_scale,
                    &mut tracks,
                )?;
                at = end;
                continue;
            }
            _ => {}
        }
        let Some(size) = element.size else {
            break;
        };
        at = element.body + size;
    }

    let video_index = tracks
        .iter()
        .position(|track| track.entry.kind == 1 && !track.entry.encoded);
    let audio_index = tracks
        .iter()
        .position(|track| track.entry.kind == 2 && !track.entry.encoded);
    let mut video = None;
    let mut audio = None;
    for (index, track) in tracks.into_iter().enumerate() {
        if Some(index) == video_index {
            video = Some(Track {
                info: VideoTrack {
                    codec: video_codec(&track.entry.codec),
                    width: track.entry.width,
                    height: track.entry.height,
                    config: track.entry.private,
                    color: track.entry.color,
                },
                samples: track.samples,
            });
        } else if Some(index) == audio_index {
            let codec = audio_codec(&track.entry);
            let config = if codec == AudioCodec::Aac && track.entry.private.is_empty() {
                aac_config_for(&track.entry)
            } else {
                track.entry.private.clone()
            };
            let mut samples = track.samples;
            if track.entry.codec_delay > 0.0 {
                samples
                    .iter_mut()
                    .for_each(|sample| sample.pts -= track.entry.codec_delay);
            }
            audio = Some(Track {
                info: AudioTrack {
                    codec,
                    sample_rate: track.entry.sample_rate.round().max(1.0) as u32,
                    channels: track.entry.channels,
                    config,
                },
                samples,
            });
        }
    }
    Ok(Media {
        format,
        duration,
        video,
        audio,
    })
}

fn read_cluster<R: Read + Seek>(
    reader: &mut Reader<R>,
    cluster: &Element,
    segment_end: u64,
    timestamp_scale: u64,
    tracks: &mut [Build],
) -> Result<u64, VideoError> {
    let end = cluster
        .size
        .map_or(segment_end, |size| (cluster.body + size).min(segment_end));
    let unit = timestamp_scale as f64 / 1e9;
    let mut cluster_time = 0u64;
    let mut at = cluster.body;
    while at < end {
        let Some(element) = reader.element(at)? else {
            return Ok(end);
        };
        if cluster.size.is_none() && SEGMENT_CHILDREN.contains(&element.id) {
            return Ok(at);
        }
        let Some(size) = element.size else {
            return Ok(end);
        };
        let element_end = (element.body + size).min(end);
        match element.id {
            CLUSTER_TIMESTAMP => cluster_time = uint(&reader.body(&element)?),
            SIMPLE_BLOCK => {
                index_block(
                    reader,
                    element.body,
                    size,
                    BlockKind::Simple,
                    cluster_time,
                    unit,
                    tracks,
                )?;
            }
            BLOCK_GROUP => {
                let mut block = None;
                let mut referenced = false;
                let mut block_duration = None;
                let mut child_at = element.body;
                while child_at < element_end {
                    let Some(child) = reader.element(child_at)? else {
                        break;
                    };
                    let Some(child_size) = child.size else {
                        break;
                    };
                    match child.id {
                        BLOCK => block = Some((child.body, child_size)),
                        REFERENCE_BLOCK => referenced = true,
                        BLOCK_DURATION => {
                            block_duration = Some(uint(&reader.body(&child)?) as f64 * unit)
                        }
                        _ => {}
                    }
                    child_at = child.body + child_size;
                }
                if let Some((body, size)) = block {
                    index_block(
                        reader,
                        body,
                        size,
                        BlockKind::Group {
                            keyframe: !referenced,
                            duration: block_duration,
                        },
                        cluster_time,
                        unit,
                        tracks,
                    )?;
                }
            }
            _ => {}
        }
        at = element_end;
    }
    Ok(end)
}

enum BlockKind {
    Simple,
    Group {
        keyframe: bool,
        duration: Option<f64>,
    },
}

fn index_block<R: Read + Seek>(
    reader: &mut Reader<R>,
    body: u64,
    size: u64,
    kind: BlockKind,
    cluster_time: u64,
    unit: f64,
    tracks: &mut [Build],
) -> Result<(), VideoError> {
    let mut head = reader.bytes(body, size.min(16) as usize)?;
    let Some((number, number_len)) = slice_vint(&head, false) else {
        return Ok(());
    };
    let Some(track) = tracks.iter_mut().find(|track| track.entry.number == number) else {
        return Ok(());
    };
    if !matches!(track.entry.kind, 1 | 2) || head.len() < number_len + 3 {
        return Ok(());
    }
    let relative = i16::from_be_bytes([head[number_len], head[number_len + 1]]);
    let flags = head[number_len + 2];
    if (flags >> 1) & 0x3 != 0 {
        head = reader.bytes(body, size.min(4096) as usize)?;
    }
    let pts = (cluster_time as i64 + i64::from(relative)) as f64 * unit;
    let (keyframe, block_duration) = match kind {
        BlockKind::Simple => (flags & 0x80 != 0, None),
        BlockKind::Group { keyframe, duration } => (keyframe, duration),
    };
    let data_start = number_len + 3;
    let frames = match lace_sizes(
        &head[data_start..],
        (flags >> 1) & 0x3,
        size - data_start as u64,
    ) {
        Some(frames) => frames,
        None => return Ok(()),
    };
    let count = frames.sizes.len();
    let frame_duration = if track.entry.default_duration > 0.0 {
        track.entry.default_duration
    } else {
        block_duration.map_or(0.0, |duration| duration / count.max(1) as f64)
    };
    let mut offset = body + data_start as u64 + frames.header as u64;
    for (index, frame_size) in frames.sizes.into_iter().enumerate() {
        track.samples.push(Sample {
            offset,
            size: frame_size as u32,
            pts: pts + frame_duration * index as f64,
            duration: frame_duration,
            keyframe: keyframe || track.entry.kind == 2,
        });
        offset += frame_size;
    }
    Ok(())
}

struct Laces {
    header: usize,
    sizes: Vec<u64>,
}

fn lace_sizes(data: &[u8], lacing: u8, total: u64) -> Option<Laces> {
    if lacing == 0 {
        return Some(Laces {
            header: 0,
            sizes: vec![total],
        });
    }
    let count = usize::from(*data.first()?) + 1;
    let mut at = 1usize;
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 0..count - 1 {
                let mut size = 0u64;
                loop {
                    let byte = *data.get(at)?;
                    at += 1;
                    size += u64::from(byte);
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        2 => {
            let each = (total - 1) / count as u64;
            return Some(Laces {
                header: 1,
                sizes: vec![each; count],
            });
        }
        _ => {
            let (first, length) = slice_vint(data.get(at..)?, false)?;
            at += length;
            sizes.push(first);
            let mut previous = first as i64;
            for _ in 1..count - 1 {
                let (raw, length) = slice_vint(data.get(at..)?, false)?;
                at += length;
                let bias = (1i64 << (7 * length - 1)) - 1;
                let size = previous + raw as i64 - bias;
                if size < 0 {
                    return None;
                }
                sizes.push(size as u64);
                previous = size;
            }
        }
    }
    let used: u64 = sizes.iter().sum::<u64>() + at as u64;
    sizes.push(total.checked_sub(used)?);
    Some(Laces { header: at, sizes })
}

pub fn split_xiph_headers(private: &[u8]) -> Option<Vec<&[u8]>> {
    let laces = lace_sizes(private, 1, private.len() as u64)?;
    let mut at = laces.header;
    let mut out = Vec::new();
    for size in laces.sizes {
        let end = at.checked_add(size as usize)?;
        out.push(private.get(at..end)?);
        at = end;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lacing_kinds_split_payload() {
        let xiph = [2u8, 255, 45, 2];
        let laces = lace_sizes(&xiph, 1, 4 + 312).unwrap();
        assert_eq!(laces.header, 4);
        assert_eq!(laces.sizes, vec![300, 2, 10]);
        let laces = lace_sizes(&[3u8], 2, 101).unwrap();
        assert_eq!(laces.sizes, vec![25; 4]);
        let ebml = [2u8, 0x80 | 100, 0xBF + 2];
        let laces = lace_sizes(&ebml, 3, 3 + 100 + 102 + 7).unwrap();
        assert_eq!(laces.sizes, vec![100, 102, 7]);
        assert!(lace_sizes(&[5u8, 255], 1, 10).is_none(), "truncated");
    }

    #[test]
    fn numbers_read_with_and_without_marker() {
        assert_eq!(slice_vint(&[0x81], false), Some((1, 1)));
        assert_eq!(
            slice_vint(&[0x1A, 0x45, 0xDF, 0xA3], true),
            Some((0x1A45_DFA3, 4))
        );
        assert_eq!(slice_vint(&[0x40, 0x02], false), Some((2, 2)));
        assert_eq!(slice_vint(&[0x00], false), None);
    }

    #[test]
    fn xiph_headers_split() {
        let private = [2u8, 3, 1, b'a', b'b', b'c', b'd', b'e', b'f'];
        let headers = split_xiph_headers(&private).unwrap();
        assert_eq!(headers, vec![&b"abc"[..], &b"d"[..], &b"ef"[..]]);
    }
}
