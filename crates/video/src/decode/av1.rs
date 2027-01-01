use std::collections::VecDeque;
use std::mem::MaybeUninit;
use std::ptr::NonNull;

use rav1d::include::dav1d::data::Dav1dData;
use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dSettings};
use rav1d::include::dav1d::headers::{
    DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I422,
};
use rav1d::include::dav1d::picture::Dav1dPicture;
use rav1d::src::lib::{
    dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings, dav1d_flush,
    dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
};

use super::{VideoDecoder, from_ticks, resolve_color, to_ticks};
use crate::VideoError;
use crate::media::VideoTrack;
use crate::picture::{ChromaLayout, Picture, Plane};

pub(super) struct Av1Decoder {
    context: Option<Dav1dContext>,
    track: VideoTrack,
    ready: VecDeque<Picture>,
}

// A dav1d context is used from one thread at a time (the player's decoding
// thread); its own worker threads are internal to it.
unsafe impl Send for Av1Decoder {}

fn again() -> i32 {
    -libc::EAGAIN
}

impl Av1Decoder {
    pub(super) fn new(track: &VideoTrack) -> Result<Self, VideoError> {
        let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
        let mut context: Option<Dav1dContext> = None;
        // SAFETY: `dav1d_default_settings` fills every field of `settings`;
        // `dav1d_open` reads it and writes the context.
        let result = unsafe {
            dav1d_default_settings(NonNull::new_unchecked(settings.as_mut_ptr()));
            let mut settings = settings.assume_init();
            let cores = std::thread::available_parallelism().map_or(2, |count| count.get());
            settings.n_threads = (cores / 2).clamp(1, 8) as i32;
            settings.max_frame_delay = 2;
            dav1d_open(
                Some(NonNull::from(&mut context)),
                Some(NonNull::from(&mut settings)),
            )
        };
        if result.0 != 0 || context.is_none() {
            return Err(VideoError::Decode(format!(
                "the AV1 decoder did not start ({})",
                result.0
            )));
        }
        Ok(Self {
            context,
            track: track.clone(),
            ready: VecDeque::new(),
        })
    }

    fn collect(&mut self) -> Result<(), VideoError> {
        loop {
            let mut picture = Dav1dPicture::default();
            // SAFETY: the context is open; `picture` is written on success
            // and released below.
            let result =
                unsafe { dav1d_get_picture(self.context, Some(NonNull::from(&mut picture))) };
            if result.0 == again() {
                return Ok(());
            }
            if result.0 != 0 {
                return Err(VideoError::Decode(format!(
                    "AV1 decoding failed ({})",
                    result.0
                )));
            }
            let converted = self.copy(&picture);
            // SAFETY: `picture` came from `dav1d_get_picture`.
            unsafe { dav1d_picture_unref(Some(NonNull::from(&mut picture))) };
            if let Some(converted) = converted {
                self.ready.push_back(converted);
            }
        }
    }

    fn copy(&self, picture: &Dav1dPicture) -> Option<Picture> {
        let width = u32::try_from(picture.p.w).ok().filter(|w| *w > 0)?;
        let height = u32::try_from(picture.p.h).ok().filter(|h| *h > 0)?;
        let layout = match picture.p.layout {
            DAV1D_PIXEL_LAYOUT_I400 => ChromaLayout::I400,
            DAV1D_PIXEL_LAYOUT_I420 => ChromaLayout::I420,
            DAV1D_PIXEL_LAYOUT_I422 => ChromaLayout::I422,
            _ => ChromaLayout::I444,
        };
        let bit_depth = u8::try_from(picture.p.bpc).ok()?;
        let (cw, ch) = match layout {
            ChromaLayout::I400 => (0, 0),
            ChromaLayout::I420 => (width.div_ceil(2), height.div_ceil(2)),
            ChromaLayout::I422 => (width.div_ceil(2), height),
            ChromaLayout::I444 => (width, height),
        };
        let wide = bit_depth > 8;
        let sizes = [(width, height), (cw, ch), (cw, ch)];
        let mut planes: [Plane; 3] = std::array::from_fn(|_| Plane::U8(Vec::new()));
        for (index, (w, h)) in sizes.into_iter().enumerate() {
            if w == 0 {
                continue;
            }
            let base = picture.data[index]?.as_ptr().cast::<u8>();
            let stride = picture.stride[usize::from(index > 0)];
            let row_bytes = w as usize * if wide { 2 } else { 1 };
            if stride.unsigned_abs() < row_bytes {
                return None;
            }
            let mut bytes = vec![0u8; row_bytes * h as usize];
            for row in 0..h as usize {
                // SAFETY: dav1d's planes hold `h` rows of `stride` bytes,
                // each at least `row_bytes` long (checked above).
                unsafe {
                    let source = base.offset(row as isize * stride);
                    std::ptr::copy_nonoverlapping(
                        source,
                        bytes.as_mut_ptr().add(row * row_bytes),
                        row_bytes,
                    );
                }
            }
            planes[index] = if wide {
                Plane::U16(
                    bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u16::from_ne_bytes(*pair))
                        .collect(),
                )
            } else {
                Plane::U8(bytes)
            };
        }
        let (stream_matrix, stream_range) = picture.seq_hdr.map_or((None, None), |header| {
            // SAFETY: a picture's sequence header lives as long as it does.
            let header = unsafe { header.as_ref() };
            (
                u8::try_from(header.mtrx).ok().filter(|code| *code != 2),
                Some(header.color_range != 0),
            )
        });
        let (matrix, full_range) =
            resolve_color(&self.track, stream_matrix, stream_range, width, height);
        Some(Picture {
            pts: from_ticks(picture.m.timestamp),
            width,
            height,
            layout,
            bit_depth,
            planes,
            strides: [width as usize, cw as usize, cw as usize],
            matrix,
            full_range,
        })
    }
}

impl VideoDecoder for Av1Decoder {
    fn send(&mut self, data: &[u8], pts: f64, _keyframe: bool) -> Result<(), VideoError> {
        if data.is_empty() {
            return Ok(());
        }
        let mut buffer = Dav1dData::default();
        // SAFETY: `dav1d_data_create` allocates `data.len()` bytes that the
        // copy fills; the buffer is handed to the decoder or released.
        unsafe {
            let target = dav1d_data_create(Some(NonNull::from(&mut buffer)), data.len());
            if target.is_null() {
                return Err(VideoError::Decode("out of memory for an AV1 frame".into()));
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), target, data.len());
        }
        buffer.m.timestamp = to_ticks(pts);
        loop {
            // SAFETY: the context is open and `buffer` is a live data buffer.
            let result = unsafe { dav1d_send_data(self.context, Some(NonNull::from(&mut buffer))) };
            if result.0 == 0 && buffer.sz == 0 {
                break;
            }
            if result.0 == 0 || result.0 == again() {
                if let Err(error) = self.collect() {
                    // SAFETY: `buffer` still holds what it was not given.
                    unsafe { dav1d_data_unref(Some(NonNull::from(&mut buffer))) };
                    return Err(error);
                }
                continue;
            }
            // SAFETY: as above.
            unsafe { dav1d_data_unref(Some(NonNull::from(&mut buffer))) };
            return Err(VideoError::Decode(format!(
                "the AV1 decoder rejected a frame ({})",
                result.0
            )));
        }
        self.collect()
    }

    fn receive(&mut self) -> Option<Picture> {
        self.ready.pop_front()
    }

    fn drain(&mut self) -> Result<(), VideoError> {
        loop {
            let before = self.ready.len();
            self.collect()?;
            self.collect()?;
            if self.ready.len() == before {
                return Ok(());
            }
        }
    }

    fn reset(&mut self) {
        // SAFETY: the context is open.
        unsafe { dav1d_flush(self.context.expect("open decoder")) };
        self.ready.clear();
    }
}

impl Drop for Av1Decoder {
    fn drop(&mut self) {
        // SAFETY: closes the context `dav1d_open` made, once.
        unsafe { dav1d_close(Some(NonNull::from(&mut self.context))) };
    }
}
