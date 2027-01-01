use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use asterune_game_core::embed::EmbedConfig;
use asterune_platform::time::{Duration, Instant};
use serde_json::{Value, json};

use super::super::page;
use super::{EmbedSize, PICTURE_BASE};

pub(in crate::playtest) struct EmbedView {
    pub(in crate::playtest) label: String,
    picture: u64,
    drawn: u64,
    size: (u32, u32),
    counted: u32,
    since: Instant,
    rate: f32,
}

struct CanvasPicture(String);

impl asterune_engine::video_frames::LiveSource for CanvasPicture {
    fn revision(&self) -> u64 {
        page::drawn(&self.0) as u64
    }

    fn read(&self, _read: &mut dyn FnMut(u32, u32, &[u8])) {}

    fn canvas_size(&self) -> Option<(u32, u32)> {
        page::canvas(&self.0).map(|canvas| (canvas.width(), canvas.height()))
    }
}

thread_local! {
    static PICTURES: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
}

pub(in crate::playtest) fn show_frame(label: &str) {
    let picture = PICTURES.with_borrow(|pictures| pictures.get(label).copied());
    if let Some(picture) = picture
        && let Some(canvas) = page::canvas(label)
    {
        asterune_engine::video_frames::copy_canvas(picture, canvas);
    }
}

impl EmbedView {
    pub(in crate::playtest) fn create(
        _token: &str,
        label: &str,
        index: usize,
    ) -> std::io::Result<Self> {
        let picture = PICTURE_BASE + index as u64;
        asterune_engine::video_frames::publish_source(
            picture,
            Arc::new(CanvasPicture(label.to_owned())),
        );
        PICTURES.with_borrow_mut(|pictures| pictures.insert(label.to_owned(), picture));
        Ok(Self {
            label: label.to_owned(),
            picture,
            drawn: 0,
            size: (0, 0),
            counted: 0,
            since: Instant::now(),
            rate: 0.0,
        })
    }

    pub(in crate::playtest) fn config(&self, size: EmbedSize) -> EmbedConfig {
        EmbedConfig {
            frames: PathBuf::new(),
            width: size.width,
            height: size.height,
            scale: size.scale,
        }
    }

    pub(in crate::playtest) fn path(&self) -> PathBuf {
        PathBuf::from("canvas")
    }

    pub(in crate::playtest) fn pace(&mut self, _interval: Option<Duration>, _on_show: bool) {}

    pub(in crate::playtest) fn pump(&mut self) -> bool {
        let drawn = page::drawn(&self.label) as u64;
        if drawn == self.drawn {
            return false;
        }
        self.drawn = drawn;
        if let Some(canvas) = page::canvas(&self.label) {
            self.size = (canvas.width(), canvas.height());
        }
        self.counted += 1;
        let elapsed = self.since.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            self.rate = self.counted as f32 / elapsed;
            self.counted = 0;
            self.since = Instant::now();
        }
        true
    }

    pub(in crate::playtest) fn frame_size(&self) -> (u32, u32) {
        if self.drawn == 0 { (0, 0) } else { self.size }
    }

    pub(in crate::playtest) fn json(&self) -> Value {
        let (width, height) = self.frame_size();
        json!({
            "label": self.label,
            "content": format!("asterune://video/{}", self.picture),
            "width": width,
            "height": height,
            "ready": self.drawn > 0,
            "fps": self.rate.round(),
            "latencyMs": 0,
        })
    }
}

impl Drop for EmbedView {
    fn drop(&mut self) {
        PICTURES.with_borrow_mut(|pictures| pictures.remove(&self.label));
        asterune_engine::video_frames::retire(self.picture);
    }
}
