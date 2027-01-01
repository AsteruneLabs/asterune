use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::VideoError;
use crate::media::{
    AudioCodec, AudioTrack, Bytes, ColorHints, Media, Sample, Track, VideoCodec, VideoTrack,
    read_up_to,
};

const MAX_HEADER_BOX: u64 = 256 * 1024 * 1024;

struct BoxHeader {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

fn read_header<R: Read + Seek>(
    reader: &mut R,
    at: u64,
    limit: u64,
) -> Result<Option<BoxHeader>, VideoError> {
    if at + 8 > limit {
        return Ok(None);
    }
    reader
        .seek(SeekFrom::Start(at))
        .map_err(|error| VideoError::Io(error.to_string()))?;
    let mut head = [0u8; 16];
    let read = read_up_to(reader, &mut head[..8])?;
    if read < 8 {
        return Ok(None);
    }
    let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
    let kind = [head[4], head[5], head[6], head[7]];
    let (body, end) = match size {
        0 => (at + 8, limit),
        1 => {
            if read_up_to(reader, &mut head[8..16])? < 8 {
                return Ok(None);
            }
            let large = u64::from_be_bytes(head[8..16].try_into().unwrap_or([0; 8]));
            (at + 16, at.saturating_add(large))
        }
        size => (at + 8, at.saturating_add(size)),
    };
    if end < body {
        return Err(VideoError::Malformed(
            "a box is shorter than its header".into(),
        ));
    }
    Ok(Some(BoxHeader {
        kind,
        body,
        end: end.min(limit),
    }))
}

fn read_body<R: Read + Seek>(reader: &mut R, header: &BoxHeader) -> Result<Vec<u8>, VideoError> {
    let size = header.end - header.body;
    if size > MAX_HEADER_BOX {
        return Err(VideoError::Unsupported(
            "the file's index is too large".into(),
        ));
    }
    reader
        .seek(SeekFrom::Start(header.body))
        .map_err(|error| VideoError::Io(error.to_string()))?;
    let mut body = vec![0u8; size as usize];
    let read = read_up_to(reader, &mut body)?;
    body.truncate(read);
    Ok(body)
}

fn children(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= data.len() {
        let size = u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as u64;
        let kind = [data[at + 4], data[at + 5], data[at + 6], data[at + 7]];
        let (body, end) = match size {
            0 => (at + 8, data.len()),
            1 => {
                if at + 16 > data.len() {
                    break;
                }
                let large = u64::from_be_bytes(data[at + 8..at + 16].try_into().unwrap_or([0; 8]));
                (at + 16, at.saturating_add(large as usize))
            }
            size => (at + 8, at.saturating_add(size as usize)),
        };
        if end < body || end > data.len() {
            break;
        }
        out.push((kind, &data[body..end]));
        at = end;
    }
    out
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(data)
        .into_iter()
        .find(|(found, _)| found == kind)
        .map(|(_, body)| body)
}

fn path<'a>(data: &'a [u8], kinds: &[&[u8; 4]]) -> Option<&'a [u8]> {
    kinds.iter().try_fold(data, |data, kind| child(data, kind))
}

#[derive(Default, Clone, Copy)]
struct TrackDefaults {
    duration: u32,
    size: u32,
    flags: u32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Handler {
    Video,
    Sound,
}

struct TrackBuild {
    id: u32,
    handler: Handler,
    timescale: u32,
    shift: f64,
    media_start: i64,
    video: Option<VideoTrack>,
    audio: Option<AudioTrack>,
    samples: Vec<Sample>,
    defaults: TrackDefaults,
    next_dts: u64,
}

pub(crate) fn read<R: Read + Seek>(reader: &mut R, length: u64) -> Result<Media, VideoError> {
    let mut tracks: Vec<TrackBuild> = Vec::new();
    let mut movie_duration = 0.0;
    let mut saw_moov = false;
    let mut at = 0u64;
    while let Some(header) = read_header(reader, at, length)? {
        match &header.kind {
            b"moov" => {
                let body = read_body(reader, &header)?;
                let (built, duration) = read_moov(&body)?;
                tracks = built;
                movie_duration = duration;
                saw_moov = true;
            }
            b"moof" if saw_moov => {
                let body = read_body(reader, &header)?;
                read_moof(&body, at, &mut tracks);
            }
            _ => {}
        }
        if header.end <= at {
            break;
        }
        at = header.end;
    }
    if !saw_moov {
        return Err(VideoError::Malformed(
            "the file has no movie header (moov)".into(),
        ));
    }
    let mut video = None;
    let mut audio = None;
    for track in tracks {
        let shift = track.shift - track.media_start as f64 / f64::from(track.timescale.max(1));
        let mut samples = track.samples;
        if shift != 0.0 {
            samples.iter_mut().for_each(|sample| sample.pts += shift);
        }
        match track.handler {
            Handler::Video if video.is_none() => {
                if let Some(info) = track.video {
                    video = Some(Track { info, samples });
                }
            }
            Handler::Sound if audio.is_none() => {
                if let Some(info) = track.audio {
                    audio = Some(Track { info, samples });
                }
            }
            _ => {}
        }
    }
    Ok(Media {
        format: "MP4",
        duration: movie_duration,
        video,
        audio,
    })
}

fn full_box(bytes: &mut Bytes) -> (u8, u32) {
    let version = bytes.u8();
    let flags = bytes.u24();
    (version, flags)
}

fn read_moov(moov: &[u8]) -> Result<(Vec<TrackBuild>, f64), VideoError> {
    let mut movie_timescale = 1000u32;
    let mut movie_duration = 0.0;
    if let Some(mvhd) = child(moov, b"mvhd") {
        let mut bytes = Bytes::new(mvhd);
        let (version, _) = full_box(&mut bytes);
        let duration = if version == 1 {
            bytes.skip(16);
            movie_timescale = bytes.u32();
            bytes.u64()
        } else {
            bytes.skip(8);
            movie_timescale = bytes.u32();
            u64::from(bytes.u32())
        };
        if movie_timescale > 0 && duration != u64::MAX && duration != u64::from(u32::MAX) {
            movie_duration = duration as f64 / f64::from(movie_timescale);
        }
    }
    let mut defaults: HashMap<u32, TrackDefaults> = HashMap::new();
    if let Some(mvex) = child(moov, b"mvex") {
        for (kind, trex) in children(mvex) {
            if &kind != b"trex" {
                continue;
            }
            let mut bytes = Bytes::new(trex);
            full_box(&mut bytes);
            let id = bytes.u32();
            bytes.skip(4);
            defaults.insert(
                id,
                TrackDefaults {
                    duration: bytes.u32(),
                    size: bytes.u32(),
                    flags: bytes.u32(),
                },
            );
        }
    }
    let mut tracks = Vec::new();
    for (kind, trak) in children(moov) {
        if &kind != b"trak" {
            continue;
        }
        if let Some(mut track) = read_trak(trak, movie_timescale)? {
            track.defaults = defaults.get(&track.id).copied().unwrap_or_default();
            tracks.push(track);
        }
    }
    Ok((tracks, movie_duration))
}

fn read_trak(trak: &[u8], movie_timescale: u32) -> Result<Option<TrackBuild>, VideoError> {
    let Some(tkhd) = child(trak, b"tkhd") else {
        return Ok(None);
    };
    let mut bytes = Bytes::new(tkhd);
    let (version, _) = full_box(&mut bytes);
    bytes.skip(if version == 1 { 16 } else { 8 });
    let id = bytes.u32();
    let Some(mdia) = child(trak, b"mdia") else {
        return Ok(None);
    };
    let handler = match child(mdia, b"hdlr").map(|hdlr| {
        let mut bytes = Bytes::new(hdlr);
        full_box(&mut bytes);
        bytes.skip(4);
        bytes.take(4).to_vec()
    }) {
        Some(kind) if kind == b"vide" => Handler::Video,
        Some(kind) if kind == b"soun" => Handler::Sound,
        _ => return Ok(None),
    };
    let mut timescale = 1u32;
    if let Some(mdhd) = child(mdia, b"mdhd") {
        let mut bytes = Bytes::new(mdhd);
        let (version, _) = full_box(&mut bytes);
        bytes.skip(if version == 1 { 16 } else { 8 });
        timescale = bytes.u32().max(1);
    }
    let (shift, media_start) = edit_list(trak, movie_timescale);
    let Some(stbl) = path(mdia, &[b"minf", b"stbl"]) else {
        return Ok(None);
    };
    let mut track = TrackBuild {
        id,
        handler,
        timescale,
        shift,
        media_start,
        video: None,
        audio: None,
        samples: Vec::new(),
        defaults: TrackDefaults::default(),
        next_dts: 0,
    };
    let Some(stsd) = child(stbl, b"stsd") else {
        return Ok(None);
    };
    let mut bytes = Bytes::new(stsd);
    full_box(&mut bytes);
    bytes.skip(4);
    let Some((format, entry)) = children(bytes.rest()).into_iter().next() else {
        return Ok(None);
    };
    match handler {
        Handler::Video => track.video = Some(video_entry(format, entry)),
        Handler::Sound => track.audio = Some(audio_entry(format, entry)),
    }
    (track.samples, track.next_dts) = sample_table(stbl, timescale)?;
    Ok(Some(track))
}

fn edit_list(trak: &[u8], movie_timescale: u32) -> (f64, i64) {
    let Some(elst) = path(trak, &[b"edts", b"elst"]) else {
        return (0.0, 0);
    };
    let mut bytes = Bytes::new(elst);
    let (version, _) = full_box(&mut bytes);
    let count = bytes.u32();
    let mut lead = 0.0;
    for _ in 0..count.min(4096) {
        let (duration, media_time) = if version == 1 {
            (bytes.u64(), bytes.i64())
        } else {
            (u64::from(bytes.u32()), i64::from(bytes.i32()))
        };
        bytes.skip(4);
        if bytes.overrun {
            break;
        }
        if media_time == -1 {
            lead += duration as f64 / f64::from(movie_timescale.max(1));
            continue;
        }
        return (lead, media_time);
    }
    (lead, 0)
}

fn video_entry(format: [u8; 4], entry: &[u8]) -> VideoTrack {
    let mut bytes = Bytes::new(entry);
    bytes.skip(24);
    let width = u32::from(bytes.u16());
    let height = u32::from(bytes.u16());
    bytes.skip(50);
    let boxes = children(bytes.rest());
    let find = |kind: &[u8; 4]| {
        boxes
            .iter()
            .find(|(found, _)| found == kind)
            .map(|(_, body)| body.to_vec())
    };
    let (codec, config) = match &format {
        b"avc1" | b"avc3" => (VideoCodec::H264, find(b"avcC")),
        b"hvc1" | b"hev1" => (VideoCodec::Hevc, find(b"hvcC")),
        b"av01" => (VideoCodec::Av1, find(b"av1C")),
        b"vp09" => (VideoCodec::Vp9, find(b"vpcC")),
        b"vp08" => (VideoCodec::Vp8, find(b"vpcC")),
        other => (
            VideoCodec::Other(String::from_utf8_lossy(other).trim().to_string()),
            None,
        ),
    };
    let mut color = ColorHints::default();
    if let Some(colr) = find(b"colr") {
        let mut bytes = Bytes::new(&colr);
        if bytes.take(4) == b"nclx" {
            bytes.skip(4);
            color.matrix = Some(bytes.u16().min(255) as u8);
            color.full_range = Some(bytes.u8() & 0x80 != 0);
        }
    }
    VideoTrack {
        codec,
        width,
        height,
        config: config.unwrap_or_default(),
        color,
    }
}

fn audio_entry(format: [u8; 4], entry: &[u8]) -> AudioTrack {
    let mut bytes = Bytes::new(entry);
    bytes.skip(8);
    let version = bytes.u16();
    bytes.skip(6);
    let mut channels = bytes.u16();
    let bits = bytes.u16();
    bytes.skip(4);
    let mut sample_rate = bytes.u32() >> 16;
    match version {
        1 => bytes.skip(16),
        2 => {
            bytes.skip(4);
            sample_rate = f64::from_bits(bytes.u64()).round().clamp(0.0, 1e6) as u32;
            channels = bytes.u32().min(64) as u16;
            bytes.skip(20);
        }
        _ => {}
    }
    let boxes = children(bytes.rest());
    let nested = boxes
        .iter()
        .find(|(kind, _)| kind == b"wave")
        .map(|(_, body)| children(body))
        .unwrap_or_default();
    let find = |kind: &[u8; 4]| {
        boxes
            .iter()
            .chain(nested.iter())
            .find(|(found, _)| found == kind)
            .map(|(_, body)| *body)
    };
    let mut config = Vec::new();
    let codec = match &format {
        b"mp4a" => match find(b"esds").and_then(es_descriptor) {
            Some((0x40 | 0x66..=0x68, specific)) => {
                config = specific;
                AudioCodec::Aac
            }
            Some((0x69 | 0x6B, _)) => AudioCodec::Mp3,
            Some((0xDD, specific)) => {
                config = specific;
                AudioCodec::Vorbis
            }
            Some((other, _)) => AudioCodec::Other(format!("MPEG-4 audio type {other:#x}")),
            None => AudioCodec::Aac,
        },
        b"Opus" => {
            if let Some(dops) = find(b"dOps") {
                config = opus_head_from_dops(dops);
            }
            AudioCodec::Opus
        }
        b"fLaC" => {
            if let Some(dfla) = find(b"dfLa") {
                config = dfla.get(4..).unwrap_or_default().to_vec();
            }
            AudioCodec::Flac
        }
        b".mp3" | b"mp3 " => AudioCodec::Mp3,
        b"sowt" => AudioCodec::Pcm {
            bits: 16,
            big_endian: false,
        },
        b"twos" => AudioCodec::Pcm {
            bits: if bits == 8 { 8 } else { 16 },
            big_endian: true,
        },
        b"in24" => AudioCodec::Pcm {
            bits: 24,
            big_endian: true,
        },
        b"in32" => AudioCodec::Pcm {
            bits: 32,
            big_endian: true,
        },
        b"fl32" => AudioCodec::PcmFloat {
            bits: 32,
            big_endian: true,
        },
        b"fl64" => AudioCodec::PcmFloat {
            bits: 64,
            big_endian: true,
        },
        other => AudioCodec::Other(String::from_utf8_lossy(other).trim().to_string()),
    };
    if codec == AudioCodec::Aac
        && let Some((rate, count)) = aac_config_format(&config)
    {
        sample_rate = rate;
        channels = count;
    }
    AudioTrack {
        codec,
        sample_rate,
        channels,
        config,
    }
}

fn es_descriptor(esds: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut bytes = Bytes::new(esds);
    full_box(&mut bytes);
    let mut object_type = None;
    let mut specific = Vec::new();
    while bytes.remaining() > 2 && !bytes.overrun {
        let tag = bytes.u8();
        let mut length = 0usize;
        for _ in 0..4 {
            let byte = bytes.u8();
            length = (length << 7) | usize::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                break;
            }
        }
        match tag {
            0x03 => {
                bytes.skip(2);
                let flags = bytes.u8();
                if flags & 0x80 != 0 {
                    bytes.skip(2);
                }
                if flags & 0x40 != 0 {
                    let url = usize::from(bytes.u8());
                    bytes.skip(url);
                }
                if flags & 0x20 != 0 {
                    bytes.skip(2);
                }
            }
            0x04 => {
                object_type = Some(bytes.u8());
                bytes.skip(12);
            }
            0x05 => {
                specific = bytes.take(length).to_vec();
                break;
            }
            _ => bytes.skip(length),
        }
    }
    object_type.map(|kind| (kind, specific))
}

pub(crate) fn aac_config_format(config: &[u8]) -> Option<(u32, u16)> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    if config.len() < 2 {
        return None;
    }
    let mut bits = BitReader::new(config);
    let mut object = bits.read(5);
    if object == 31 {
        object = 32 + bits.read(6);
    }
    let index = bits.read(4);
    let rate = if index == 15 {
        bits.read(24)
    } else {
        RATES.get(index as usize).copied()?
    };
    let channels = match bits.read(4) {
        0 => 2,
        7 => 8,
        count => count,
    };
    (object != 0 && rate > 0 && !bits.overrun).then_some((rate, channels as u16))
}

struct BitReader<'a> {
    data: &'a [u8],
    at: usize,
    overrun: bool,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            overrun: false,
        }
    }

    fn read(&mut self, count: u32) -> u32 {
        let mut value = 0;
        for _ in 0..count {
            let bit = match self.data.get(self.at / 8) {
                Some(byte) => (byte >> (7 - self.at % 8)) & 1,
                None => {
                    self.overrun = true;
                    0
                }
            };
            value = (value << 1) | u32::from(bit);
            self.at += 1;
        }
        value
    }
}

fn opus_head_from_dops(dops: &[u8]) -> Vec<u8> {
    let mut bytes = Bytes::new(dops);
    bytes.skip(1);
    let channels = bytes.u8();
    let pre_skip = bytes.u16();
    let rate = bytes.u32();
    let gain = bytes.u16();
    let family = bytes.u8();
    let mut head = b"OpusHead".to_vec();
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&rate.to_le_bytes());
    head.extend_from_slice(&gain.to_le_bytes());
    head.push(family);
    if family != 0 {
        head.extend_from_slice(bytes.take(2 + usize::from(channels)));
    }
    head
}

fn sample_table(stbl: &[u8], timescale: u32) -> Result<(Vec<Sample>, u64), VideoError> {
    let scale = f64::from(timescale.max(1));
    let sizes = sample_sizes(stbl);
    let count = sizes.len();
    if count == 0 {
        return Ok((Vec::new(), 0));
    }
    let offsets = chunk_offsets(stbl);
    let mut runs = Vec::new();
    if let Some(stsc) = child(stbl, b"stsc") {
        let mut bytes = Bytes::new(stsc);
        full_box(&mut bytes);
        let entries = bytes.u32();
        for _ in 0..entries {
            let first = bytes.u32();
            let per_chunk = bytes.u32();
            bytes.skip(4);
            if bytes.overrun {
                break;
            }
            runs.push((first.max(1), per_chunk));
        }
    }
    let mut positions = Vec::with_capacity(count);
    'chunks: for (index, &offset) in offsets.iter().enumerate() {
        let chunk = index as u32 + 1;
        let per_chunk = runs
            .iter()
            .rev()
            .find(|(first, _)| *first <= chunk)
            .map_or(1, |(_, per)| *per);
        let mut at = offset;
        for _ in 0..per_chunk {
            let Some(&size) = sizes.get(positions.len()) else {
                break 'chunks;
            };
            positions.push(at);
            at += u64::from(size);
        }
    }
    if positions.len() < count {
        return Err(VideoError::Malformed(
            "the sample table names fewer chunks than samples".into(),
        ));
    }
    let mut decode_times = Vec::with_capacity(count);
    let mut durations = Vec::with_capacity(count);
    let mut time = 0u64;
    if let Some(stts) = child(stbl, b"stts") {
        let mut bytes = Bytes::new(stts);
        full_box(&mut bytes);
        let entries = bytes.u32();
        for _ in 0..entries {
            let run = bytes.u32();
            let delta = bytes.u32();
            if bytes.overrun {
                break;
            }
            for _ in 0..run {
                if decode_times.len() == count {
                    break;
                }
                decode_times.push(time);
                durations.push(delta);
                time += u64::from(delta);
            }
        }
    }
    while decode_times.len() < count {
        decode_times.push(time);
        durations.push(0);
    }
    let mut offsets_cts = vec![0i64; count];
    if let Some(ctts) = child(stbl, b"ctts") {
        let mut bytes = Bytes::new(ctts);
        full_box(&mut bytes);
        let entries = bytes.u32();
        let mut index = 0usize;
        for _ in 0..entries {
            let run = bytes.u32();
            let offset = i64::from(bytes.i32());
            if bytes.overrun {
                break;
            }
            for _ in 0..run {
                if index == count {
                    break;
                }
                offsets_cts[index] = offset;
                index += 1;
            }
        }
    }
    let mut keyframes: Option<Vec<bool>> = None;
    if let Some(stss) = child(stbl, b"stss") {
        let mut flags = vec![false; count];
        let mut bytes = Bytes::new(stss);
        full_box(&mut bytes);
        let entries = bytes.u32();
        for _ in 0..entries {
            let number = bytes.u32() as usize;
            if bytes.overrun {
                break;
            }
            if (1..=count).contains(&number) {
                flags[number - 1] = true;
            }
        }
        keyframes = Some(flags);
    }
    let samples = (0..count)
        .map(|index| Sample {
            offset: positions[index],
            size: sizes[index],
            pts: (decode_times[index] as i64 + offsets_cts[index]) as f64 / scale,
            duration: f64::from(durations[index]) / scale,
            keyframe: keyframes.as_ref().is_none_or(|flags| flags[index]),
        })
        .collect();
    Ok((samples, time))
}

fn sample_sizes(stbl: &[u8]) -> Vec<u32> {
    if let Some(stsz) = child(stbl, b"stsz") {
        let mut bytes = Bytes::new(stsz);
        full_box(&mut bytes);
        let size = bytes.u32();
        let count = bytes.u32() as usize;
        if size != 0 {
            return vec![size; count.min(1 << 26)];
        }
        let count = count.min(bytes.remaining() / 4);
        return (0..count).map(|_| bytes.u32()).collect();
    }
    if let Some(stz2) = child(stbl, b"stz2") {
        let mut bytes = Bytes::new(stz2);
        full_box(&mut bytes);
        bytes.skip(3);
        let field = bytes.u8();
        let count = bytes.u32() as usize;
        return match field {
            4 => {
                let packed = bytes.take(count.div_ceil(2));
                (0..count.min(packed.len() * 2))
                    .map(|index| {
                        let byte = packed[index / 2];
                        u32::from(if index % 2 == 0 {
                            byte >> 4
                        } else {
                            byte & 0xF
                        })
                    })
                    .collect()
            }
            8 => bytes
                .take(count)
                .iter()
                .map(|&size| u32::from(size))
                .collect(),
            16 => (0..count.min(bytes.remaining() / 2))
                .map(|_| u32::from(bytes.u16()))
                .collect(),
            _ => Vec::new(),
        };
    }
    Vec::new()
}

fn chunk_offsets(stbl: &[u8]) -> Vec<u64> {
    if let Some(stco) = child(stbl, b"stco") {
        let mut bytes = Bytes::new(stco);
        full_box(&mut bytes);
        let count = (bytes.u32() as usize).min(bytes.remaining() / 4);
        return (0..count).map(|_| u64::from(bytes.u32())).collect();
    }
    if let Some(co64) = child(stbl, b"co64") {
        let mut bytes = Bytes::new(co64);
        full_box(&mut bytes);
        let count = (bytes.u32() as usize).min(bytes.remaining() / 8);
        return (0..count).map(|_| bytes.u64()).collect();
    }
    Vec::new()
}

fn read_moof(moof: &[u8], moof_start: u64, tracks: &mut [TrackBuild]) {
    for (kind, traf) in children(moof) {
        if &kind != b"traf" {
            continue;
        }
        let Some(tfhd) = child(traf, b"tfhd") else {
            continue;
        };
        let mut bytes = Bytes::new(tfhd);
        let (_, flags) = full_box(&mut bytes);
        let id = bytes.u32();
        let Some(track) = tracks.iter_mut().find(|track| track.id == id) else {
            continue;
        };
        let mut defaults = track.defaults;
        let mut base = moof_start;
        if flags & 0x1 != 0 {
            base = bytes.u64();
        }
        if flags & 0x2 != 0 {
            bytes.skip(4);
        }
        if flags & 0x8 != 0 {
            defaults.duration = bytes.u32();
        }
        if flags & 0x10 != 0 {
            defaults.size = bytes.u32();
        }
        if flags & 0x20 != 0 {
            defaults.flags = bytes.u32();
        }
        if let Some(tfdt) = child(traf, b"tfdt") {
            let mut bytes = Bytes::new(tfdt);
            let (version, _) = full_box(&mut bytes);
            track.next_dts = if version == 1 {
                bytes.u64()
            } else {
                u64::from(bytes.u32())
            };
        }
        let scale = f64::from(track.timescale.max(1));
        let mut data_end = base;
        for (kind, trun) in children(traf) {
            if &kind != b"trun" {
                continue;
            }
            let mut bytes = Bytes::new(trun);
            let (_, flags) = full_box(&mut bytes);
            let count = bytes.u32();
            let mut at = if flags & 0x1 != 0 {
                base.saturating_add_signed(i64::from(bytes.i32()))
            } else {
                data_end
            };
            let first_flags = (flags & 0x4 != 0).then(|| bytes.u32());
            for index in 0..count {
                let duration = if flags & 0x100 != 0 {
                    bytes.u32()
                } else {
                    defaults.duration
                };
                let size = if flags & 0x200 != 0 {
                    bytes.u32()
                } else {
                    defaults.size
                };
                let sample_flags = if flags & 0x400 != 0 {
                    bytes.u32()
                } else if index == 0 {
                    first_flags.unwrap_or(defaults.flags)
                } else {
                    defaults.flags
                };
                let offset = if flags & 0x800 != 0 {
                    i64::from(bytes.i32())
                } else {
                    0
                };
                if bytes.overrun {
                    break;
                }
                track.samples.push(Sample {
                    offset: at,
                    size,
                    pts: (track.next_dts as i64 + offset) as f64 / scale,
                    duration: f64::from(duration) / scale,
                    keyframe: sample_flags & 0x0001_0000 == 0,
                });
                track.next_dts += u64::from(duration);
                at += u64::from(size);
            }
            data_end = at;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_configs_name_rate_and_channels() {
        assert_eq!(aac_config_format(&[0x11, 0x90]), Some((48_000, 2)));
        assert_eq!(aac_config_format(&[0x12, 0x08]), Some((44_100, 1)));
        assert_eq!(aac_config_format(&[0x12]), None);
    }

    #[test]
    fn descriptors_yield_object_type_and_config() {
        let esds = [
            0, 0, 0, 0, 0x03, 0x19, 0x00, 0x01, 0x00, 0x04, 0x11, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0x05, 0x02, 0x11, 0x90,
        ];
        assert_eq!(es_descriptor(&esds), Some((0x40, vec![0x11, 0x90])));
    }

    #[test]
    fn truncated_boxes_stop_walk() {
        let data = [
            0, 0, 0, 12, b'f', b'r', b'e', b'e', 0, 0, 0, 0, 0, 0, 0, 99, b'x',
        ];
        let found = children(&data);
        assert_eq!(found.len(), 1);
        assert_eq!(&found[0].0, b"free");
    }
}
