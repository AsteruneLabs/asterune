use asterune_platform::time::Duration;
use std::path::PathBuf;
use std::sync::Arc;

use asterune_game_core::embed::{EmbedConfig, FrameChannel, FrameInfo, channel_dir, clock_nanos};
use serde_json::{Value, json};

use super::{EmbedSize, PICTURE_BASE};

const MAX_PIXELS: usize = 3840 * 2160;

const UNDRAWN: Duration = Duration::from_millis(100);

pub(in crate::playtest) struct EmbedView {
    pub(in crate::playtest) label: String,
    channel: Arc<FrameChannel>,
    picture: u64,
    shown: Option<FrameInfo>,
    interval: Option<Duration>,
    on_show: bool,
    counted: u64,
    since: asterune_platform::time::Instant,
    rate: f32,
    age: f32,
    ages: (f32, u32),
    average_age: f32,
}

struct ChannelPicture(Arc<FrameChannel>);

impl asterune_engine::video_frames::LiveSource for ChannelPicture {
    fn revision(&self) -> u64 {
        self.0.take_newer();
        if let Some(interval) = self.0.interval() {
            self.0
                .set_next_take(Some(clock_nanos() + interval.as_nanos() as u64));
        }
        self.0.shown().map_or(0, |info| info.serial)
    }

    fn read(&self, read: &mut dyn FnMut(u32, u32, &[u8])) {
        self.0
            .with_shown(|info, pixels| read(info.width, info.height, pixels));
    }
}

impl EmbedView {
    pub(in crate::playtest) fn create(
        token: &str,
        label: &str,
        index: usize,
    ) -> std::io::Result<Self> {
        let name: String = format!("{token}-{label}")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let file = format!("asterune-frames-{name}");
        let channel = match FrameChannel::create(&channel_dir().join(&file), MAX_PIXELS) {
            Ok(channel) => channel,
            Err(error) if channel_dir() != asterune_platform::fs::temp_dir() => {
                tracing::debug!(
                    "Failed to create frame channel in {}: {error}",
                    channel_dir().display()
                );
                FrameChannel::create(&asterune_platform::fs::temp_dir().join(&file), MAX_PIXELS)?
            }
            Err(error) => return Err(error),
        };
        let channel = Arc::new(channel);
        let picture = PICTURE_BASE + index as u64;
        asterune_engine::video_frames::publish_source(
            picture,
            Arc::new(ChannelPicture(Arc::clone(&channel))),
        );
        Ok(Self {
            label: label.to_owned(),
            channel,
            picture,
            shown: None,
            interval: None,
            on_show: false,
            counted: 0,
            since: asterune_platform::time::Instant::now(),
            rate: 0.0,
            age: 0.0,
            ages: (0.0, 0),
            average_age: 0.0,
        })
    }

    pub(in crate::playtest) fn config(&self, size: EmbedSize) -> EmbedConfig {
        EmbedConfig {
            frames: self.channel.path().to_path_buf(),
            width: size.width,
            height: size.height,
            scale: size.scale,
        }
    }

    pub(in crate::playtest) fn path(&self) -> PathBuf {
        self.channel.path().to_path_buf()
    }

    pub(in crate::playtest) fn pace(&mut self, interval: Option<Duration>, on_show: bool) {
        if self.interval != interval {
            self.interval = interval;
            self.channel.set_interval(interval);
        }
        if self.on_show != on_show {
            self.on_show = on_show;
            if !on_show {
                self.channel.set_next_take(None);
            }
        }
    }

    pub(in crate::playtest) fn pump(&mut self) -> bool {
        let drawn = self.on_show
            && self.channel.shown().is_some_and(|info| {
                clock_nanos().saturating_sub(info.taken) < UNDRAWN.as_nanos() as u64
            });
        if !drawn {
            self.channel.take_newer();
        }
        let Some(info) = self.channel.shown() else {
            return false;
        };
        if self.shown.is_some_and(|shown| shown.serial == info.serial) {
            return false;
        }
        self.shown = Some(info);
        self.age = info.taken.saturating_sub(info.began) as f32 / 1e6;
        self.ages.0 += self.age;
        self.ages.1 += 1;
        self.counted += 1;
        let elapsed = self.since.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            self.rate = self.counted as f32 / elapsed;
            self.average_age = self.ages.0 / self.ages.1.max(1) as f32;
            self.counted = 0;
            self.ages = (0.0, 0);
            self.since = asterune_platform::time::Instant::now();
        }
        true
    }

    pub(in crate::playtest) fn frame_size(&self) -> (u32, u32) {
        self.shown.map_or((0, 0), |info| (info.width, info.height))
    }

    pub(in crate::playtest) fn json(&self) -> Value {
        let (width, height) = self.frame_size();
        json!({
            "label": self.label,
            "content": format!("asterune://video/{}", self.picture),
            "width": width,
            "height": height,
            "ready": self.shown.is_some(),
            "fps": self.rate.round(),
            "latencyMs": self.average_age.round(),
        })
    }

    #[cfg(test)]
    pub(in crate::playtest) fn stats(&self) -> Value {
        let shown = self.channel.shown();
        let ms = |from: u64, to: u64| to.saturating_sub(from) as f32 / 1e6;
        let (age, made, waited) = shown.map_or((0.0, 0.0, 0.0), |info| {
            (
                ms(info.began, info.taken),
                ms(info.began, info.written),
                ms(info.written, info.taken),
            )
        });
        json!({
            "serial": shown.map_or(0, |info| info.serial),
            "ageMs": age,
            "madeMs": made,
            "waitedMs": waited,
            "latencyMs": self.average_age,
            "fps": self.rate,
        })
    }
}

impl Drop for EmbedView {
    fn drop(&mut self) {
        asterune_engine::video_frames::retire(self.picture);
        let _ = asterune_platform::fs::remove_file(self.channel.path());
    }
}

#[cfg(test)]
mod tests {
    use super::super::HIDDEN_INTERVAL;
    use super::*;

    fn game_frame(game: &mut FrameChannel, value: u8) {
        let rows = vec![value; 8 * 4 * 4];
        assert!(game.write_rows(8, 4, clock_nanos(), &rows, 8 * 4));
    }

    #[test]
    fn visible_embed_view_consumes_frames_on_draw() {
        use asterune_engine::video_frames;
        let mut view = EmbedView::create(
            &format!("t{}", asterune_platform::process_id()),
            "Client",
            900,
        )
        .expect("a channel");
        let mut game = FrameChannel::open(&view.path()).expect("the game's side");
        let content = view.json()["content"].as_str().unwrap().to_owned();
        assert_eq!(view.json()["ready"], false);
        game_frame(&mut game, 1);
        assert!(view.pump());
        assert_eq!(view.json()["ready"], true);
        assert_eq!(view.frame_size(), (8, 4));
        assert!(!view.pump(), "nothing new");
        let (_, shown) = video_frames::current(&content).expect("its picture");
        assert_eq!((shown.width, shown.height, shown.pixels[0]), (8, 4, 1));
        let every = Duration::from_micros(6944);
        view.pace(Some(every), true);
        assert_eq!(game.interval(), Some(every));
        game_frame(&mut game, 2);
        let before = clock_nanos();
        let (revision, frame) = video_frames::current(&content).unwrap();
        assert_eq!(frame.pixels[0], 2, "taken as it was drawn");
        let next = game.next_take().expect("when Studio looks next");
        assert!(next >= before + every.as_nanos() as u64 - 1_000_000);
        game_frame(&mut game, 3);
        assert!(view.pump(), "the frame the picture took is counted");
        assert_eq!(view.channel.shown().unwrap().serial, revision);
        assert_eq!(video_frames::current(&content).unwrap().1.pixels[0], 3);
        view.pace(Some(HIDDEN_INTERVAL), false);
        assert_eq!(game.interval(), Some(HIDDEN_INTERVAL));
        assert_eq!(game.next_take(), None);
        game_frame(&mut game, 4);
        assert!(view.pump());
        assert_eq!(view.channel.shown().unwrap().serial, 4);
    }
}
