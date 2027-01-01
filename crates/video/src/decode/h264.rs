use std::collections::VecDeque;
use std::ptr::null_mut;

use openh264::OpenH264API;
use openh264::decoder::{Decoder, DecoderConfig, Flush};
use openh264_sys2::{DECODER_OPTION_END_OF_STREAM, SBufferInfo};

use super::{VideoDecoder, from_ticks, resolve_color, to_ticks};
use crate::VideoError;
use crate::media::VideoTrack;
use crate::picture::{ChromaLayout, Picture, Plane};

const START_CODE: [u8; 4] = [0, 0, 0, 1];

pub(super) struct H264Decoder {
    decoder: Decoder,
    track: VideoTrack,
    length_size: usize,
    parameter_sets: Vec<u8>,
    color: (Option<u8>, Option<bool>),
    ready: VecDeque<Picture>,
    scratch: Vec<u8>,
}

impl H264Decoder {
    pub(super) fn new(track: &VideoTrack) -> Result<Self, VideoError> {
        let (length_size, sets) = parse_avcc(&track.config);
        if let Some(profile) = sets
            .iter()
            .find(|set| set.first().is_some_and(|header| header & 0x1F == 7))
            .and_then(|sps| sps.get(1))
            .filter(|profile| matches!(profile, 110 | 122 | 244 | 44))
        {
            let name = match profile {
                110 => "High 10",
                122 => "High 4:2:2",
                _ => "High 4:4:4",
            };
            return Err(VideoError::Unsupported(format!(
                "H.264 {name} video is not supported; encode it as 8-bit 4:2:0 (yuv420p) or as AV1"
            )));
        }
        let decoder = open()?;
        let mut parameter_sets = Vec::new();
        let mut color = (None, None);
        for set in &sets {
            if set.first().is_some_and(|header| header & 0x1F == 7) {
                color = sps_color(set);
            }
            parameter_sets.extend_from_slice(&START_CODE);
            parameter_sets.extend_from_slice(set);
        }
        Ok(Self {
            decoder,
            track: track.clone(),
            length_size,
            parameter_sets,
            color,
            ready: VecDeque::new(),
            scratch: Vec::new(),
        })
    }

    fn annex_b(&mut self, data: &[u8], keyframe: bool) {
        self.scratch.clear();
        if keyframe {
            self.scratch.extend_from_slice(&self.parameter_sets);
        }
        if self.length_size == 0 || data.starts_with(&START_CODE) || data.starts_with(&[0, 0, 1]) {
            self.scratch.extend_from_slice(data);
            return;
        }
        let mut at = 0usize;
        while at + self.length_size <= data.len() {
            let length = data[at..at + self.length_size]
                .iter()
                .fold(0usize, |value, byte| (value << 8) | usize::from(*byte));
            at += self.length_size;
            let end = at.saturating_add(length).min(data.len());
            let unit = &data[at..end];
            if unit.first().is_some_and(|header| header & 0x1F == 7) {
                self.color = sps_color(unit);
            }
            self.scratch.extend_from_slice(&START_CODE);
            self.scratch.extend_from_slice(unit);
            at = end;
        }
    }

    fn take(&mut self, planes: &[*mut u8; 3], info: &SBufferInfo) {
        if info.iBufferStatus != 1 || planes.iter().any(|plane| plane.is_null()) {
            return;
        }
        // SAFETY: a ready buffer's description is the system-memory one.
        let buffer = unsafe { info.UsrData.sSystemBuffer };
        let (Ok(width), Ok(height)) = (u32::try_from(buffer.iWidth), u32::try_from(buffer.iHeight))
        else {
            return;
        };
        let (Ok(luma_stride), Ok(chroma_stride)) = (
            usize::try_from(buffer.iStride[0]),
            usize::try_from(buffer.iStride[1]),
        ) else {
            return;
        };
        if width == 0 || height == 0 || luma_stride < width as usize {
            return;
        }
        let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
        if chroma_stride < cw {
            return;
        }
        let copy = |plane: *mut u8, stride: usize, w: usize, h: usize| {
            let mut out = Vec::with_capacity(w * h);
            for row in 0..h {
                // SAFETY: OpenH264's planes hold `h` rows of `stride` bytes.
                let line = unsafe { std::slice::from_raw_parts(plane.add(row * stride), w) };
                out.extend_from_slice(line);
            }
            out
        };
        let planes = [
            Plane::U8(copy(
                planes[0],
                luma_stride,
                width as usize,
                height as usize,
            )),
            Plane::U8(copy(planes[1], chroma_stride, cw, ch)),
            Plane::U8(copy(planes[2], chroma_stride, cw, ch)),
        ];
        let (matrix, full_range) =
            resolve_color(&self.track, self.color.0, self.color.1, width, height);
        self.ready.push_back(Picture {
            pts: from_ticks(info.uiOutYuvTimeStamp as i64),
            width,
            height,
            layout: ChromaLayout::I420,
            bit_depth: 8,
            planes,
            strides: [width as usize, cw, cw],
            matrix,
            full_range,
        });
    }
}

impl VideoDecoder for H264Decoder {
    fn send(&mut self, data: &[u8], pts: f64, keyframe: bool) -> Result<(), VideoError> {
        self.annex_b(data, keyframe);
        if self.scratch.is_empty() {
            return Ok(());
        }
        let mut planes = [null_mut::<u8>(); 3];
        let mut info = SBufferInfo {
            uiInBsTimeStamp: to_ticks(pts) as u64,
            ..Default::default()
        };
        // SAFETY: the decoder is initialized; `scratch` outlives the call and
        // OpenH264 writes the plane pointers and `info`. Despite its name,
        // "no delay" decoding is the one that reorders B-frames (and decodes
        // each access unit as it arrives, not when the next one starts).
        let state = unsafe {
            self.decoder.raw_api().decode_frame_no_delay(
                self.scratch.as_ptr(),
                self.scratch.len() as i32,
                planes.as_mut_ptr(),
                &raw mut info,
            )
        };
        self.take(&planes, &info);
        if state != 0 && keyframe && info.iBufferStatus != 1 && self.ready.is_empty() {
            let mut planes = [null_mut::<u8>(); 3];
            let mut retry = SBufferInfo::default();
            // SAFETY: as above; an empty input asks for a held frame.
            unsafe {
                self.decoder.raw_api().decode_frame_no_delay(
                    std::ptr::null(),
                    0,
                    planes.as_mut_ptr(),
                    &raw mut retry,
                )
            };
            self.take(&planes, &retry);
        }
        Ok(())
    }

    fn receive(&mut self) -> Option<Picture> {
        self.ready.pop_front()
    }

    fn drain(&mut self) -> Result<(), VideoError> {
        let mut end_of_stream: i32 = 1;
        // SAFETY: sets one integer option of an initialized decoder.
        unsafe {
            self.decoder.raw_api().set_option(
                DECODER_OPTION_END_OF_STREAM,
                (&raw mut end_of_stream).cast(),
            );
        }
        for _ in 0..32 {
            let mut planes = [null_mut::<u8>(); 3];
            let mut info = SBufferInfo::default();
            // SAFETY: flushing one held frame of an initialized decoder.
            unsafe {
                self.decoder
                    .raw_api()
                    .flush_frame(planes.as_mut_ptr(), &raw mut info)
            };
            if info.iBufferStatus != 1 {
                break;
            }
            self.take(&planes, &info);
        }
        Ok(())
    }

    fn reset(&mut self) {
        if let Ok(decoder) = open() {
            self.decoder = decoder;
        }
        self.ready.clear();
    }
}

fn open() -> Result<Decoder, VideoError> {
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    Decoder::with_api_config(OpenH264API::from_source(), config)
        .map_err(|error| VideoError::Decode(format!("the H.264 decoder did not start: {error}")))
}

fn parse_avcc(config: &[u8]) -> (usize, Vec<Vec<u8>>) {
    if config.len() < 7 || config[0] != 1 {
        return (0, Vec::new());
    }
    let length_size = usize::from(config[4] & 0x3) + 1;
    let mut sets = Vec::new();
    let mut at = 5usize;
    for count_mask in [0x1Fu8, 0xFF] {
        let Some(&count) = config.get(at) else {
            break;
        };
        at += 1;
        for _ in 0..(count & count_mask) {
            let Some(length) = config.get(at..at + 2) else {
                return (length_size, sets);
            };
            let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
            at += 2;
            let Some(set) = config.get(at..at + length) else {
                return (length_size, sets);
            };
            sets.push(set.to_vec());
            at += length;
        }
    }
    (length_size, sets)
}

struct Golomb {
    data: Vec<u8>,
    at: usize,
}

impl Golomb {
    fn new(unit: &[u8]) -> Self {
        let mut data = Vec::with_capacity(unit.len());
        let mut zeros = 0;
        for &byte in unit {
            if zeros >= 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            data.push(byte);
        }
        Self { data, at: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = (byte >> (7 - self.at % 8)) & 1;
        self.at += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |value, _| Some((value << 1) | self.bit()?))
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let value = self.ue()?;
        Some(if value % 2 == 1 {
            value.div_ceil(2) as i32
        } else {
            -((value / 2) as i32)
        })
    }
}

fn sps_color(unit: &[u8]) -> (Option<u8>, Option<bool>) {
    sps_vui_color(unit).unwrap_or((None, None))
}

fn sps_vui_color(unit: &[u8]) -> Option<(Option<u8>, Option<bool>)> {
    let mut bits = Golomb::new(unit.get(1..)?);
    let profile = bits.bits(8)?;
    bits.bits(16)?;
    bits.ue()?;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        let chroma_format = bits.ue()?;
        if chroma_format == 3 {
            bits.bit()?;
        }
        bits.ue()?;
        bits.ue()?;
        bits.bit()?;
        if bits.bit()? == 1 {
            let lists = if chroma_format == 3 { 12 } else { 8 };
            for list in 0..lists {
                if bits.bit()? == 1 {
                    let size = if list < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + bits.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    bits.ue()?;
    match bits.ue()? {
        0 => {
            bits.ue()?;
        }
        1 => {
            bits.bit()?;
            bits.se()?;
            bits.se()?;
            for _ in 0..bits.ue()?.min(255) {
                bits.se()?;
            }
        }
        _ => {}
    }
    bits.ue()?;
    bits.bit()?;
    bits.ue()?;
    bits.ue()?;
    if bits.bit()? == 0 {
        bits.bit()?;
    }
    bits.bit()?;
    if bits.bit()? == 1 {
        for _ in 0..4 {
            bits.ue()?;
        }
    }
    if bits.bit()? == 0 {
        return Some((None, None));
    }
    if bits.bit()? == 1 && bits.bits(8)? == 255 {
        bits.bits(32)?;
    }
    if bits.bit()? == 1 {
        bits.bit()?;
    }
    if bits.bit()? == 0 {
        return Some((None, None));
    }
    bits.bits(3)?;
    let full_range = bits.bit()? == 1;
    let matrix = if bits.bit()? == 1 {
        bits.bits(16)?;
        Some(bits.bits(8)? as u8).filter(|code| *code != 2)
    } else {
        None
    };
    Some((matrix, Some(full_range)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avcc_yields_parameter_sets() {
        let config = [
            1, 0x64, 0, 0x1F, 0xFF, 0xE1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 9,
        ];
        let (length, sets) = parse_avcc(&config);
        assert_eq!(length, 4);
        assert_eq!(sets, vec![vec![0x67, 1, 2], vec![0x68, 9]]);
        assert_eq!(parse_avcc(&[0; 3]), (0, Vec::new()));
    }

    #[test]
    fn golomb_codes_and_emulation_prevention() {
        let mut bits = Golomb::new(&[0b1010_0110, 0b0100_0000]);
        assert_eq!(bits.ue(), Some(0));
        assert_eq!(bits.ue(), Some(1));
        assert_eq!(bits.ue(), Some(2));
        assert_eq!(bits.ue(), Some(3));
        assert_eq!(Golomb::new(&[0, 0, 3, 1]).data, vec![0, 0, 1]);
    }
}
