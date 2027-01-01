use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::assets::{self, AssetKind};
use crate::gui::VideoProperties;

pub const STATUS_NONE: u8 = 0;
pub const STATUS_LOADING: u8 = 1;
pub const STATUS_LOADED: u8 = 2;
pub const STATUS_FAILED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoMeta {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    Pending,
    Ready(VideoMeta),
    Failed(String),
}

pub fn resolve(content: &str) -> Result<asterune_media::Source, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("no video is set".into());
    }
    if trimmed.starts_with(assets::SCHEME) {
        let (path, located) = assets::locate_content(trimmed).map_err(|error| error.to_string())?;
        if path.kind() != AssetKind::Video {
            return Err(format!(
                "{} is {}, not a video",
                path.content_id(),
                path.kind().label().to_lowercase()
            ));
        }
        return Ok(match located {
            assets::Located::File(file) => asterune_media::Source::Path(file),
            stored => asterune_media::Source::stream(move || {
                let length = stored.len().map_err(std::io::Error::other)?;
                let reader = stored.open().map_err(std::io::Error::other)?;
                Ok((
                    Box::new(reader) as Box<dyn asterune_media::ReadSeek>,
                    length,
                ))
            }),
        });
    }
    let raw = asterune_fs::path::from_file_url(trimmed).unwrap_or(trimmed);
    if Path::new(raw).is_absolute() {
        return Ok(asterune_media::Source::Path(PathBuf::from(raw)));
    }
    Err(format!("{trimmed} is not a video asset (asset://…)"))
}

type Cache = Mutex<HashMap<String, (u64, Arc<Mutex<Probe>>)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub fn probe(content: &str) -> Probe {
    let generation = assets::library_generation();
    let entry = {
        let mut cache = cache().lock().unwrap_or_else(|p| p.into_inner());
        if let Some((seen, entry)) = cache.get(content)
            && *seen == generation
        {
            Arc::clone(entry)
        } else {
            let entry = Arc::new(Mutex::new(Probe::Pending));
            cache.insert(content.to_owned(), (generation, Arc::clone(&entry)));
            let job = Arc::clone(&entry);
            let content = content.to_owned();
            let started = asterune_platform::thread::Builder::new()
                .name("asterune-video-probe".into())
                .spawn(move || {
                    let result = read_meta(&content);
                    *job.lock().unwrap_or_else(|p| p.into_inner()) = result;
                });
            if let Err(error) = started {
                *entry.lock().unwrap_or_else(|p| p.into_inner()) =
                    Probe::Failed(format!("could not read the video: {error}"));
            }
            entry
        }
    };
    entry.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

fn read_meta(content: &str) -> Probe {
    let path = match resolve(content) {
        Ok(path) => path,
        Err(error) => return Probe::Failed(error),
    };
    match asterune_media::inspect(path) {
        Ok(info) if info.duration > 0.0 => Probe::Ready(VideoMeta {
            duration: info.duration,
            width: info.width,
            height: info.height,
            frame_rate: info.frame_rate as f32,
        }),
        Ok(_) => Probe::Failed("the video has no length".into()),
        Err(error) => Probe::Failed(error.to_string()),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VideoEvent {
    Loaded,
    LoadFailed(String),
    Played,
    Paused,
    Stopped,
    DidLoop,
    Ended,
}

pub fn step(
    video: &mut VideoProperties,
    dt: f64,
    shown: bool,
    probe: impl FnOnce(&str) -> Probe,
) -> Vec<VideoEvent> {
    let mut events = Vec::new();
    if video.probed != video.asset {
        video.probed = video.asset.clone();
        video.duration = 0.0;
        video.resolution = [0, 0];
        video.frame_rate = 0.0;
        video.failure.clear();
        video.status = if video.asset.trim().is_empty() {
            STATUS_NONE
        } else {
            STATUS_LOADING
        };
    }
    if video.status == STATUS_LOADING {
        match probe(&video.asset) {
            Probe::Pending => {}
            Probe::Ready(meta) => {
                video.duration = meta.duration;
                video.resolution = [meta.width, meta.height];
                video.frame_rate = meta.frame_rate;
                video.status = STATUS_LOADED;
                video.position = video.position.min(meta.duration);
                video.cue = video.cue.min(meta.duration);
            }
            Probe::Failed(reason) => {
                video.failure = reason;
                video.status = STATUS_FAILED;
            }
        }
    }
    if video.announced != video.status {
        video.announced = video.status;
        match video.status {
            STATUS_LOADED => events.push(VideoEvent::Loaded),
            STATUS_FAILED => events.push(VideoEvent::LoadFailed(video.failure.clone())),
            _ => {}
        }
    }
    if shown && !video.autoplayed {
        video.autoplayed = true;
        if video.autoplay && !video.playing {
            video.playing = true;
            video.cue_to(video.position);
            events.push(VideoEvent::Played);
        }
    }
    if !video.playing || video.status != STATUS_LOADED || video.duration <= 0.0 {
        return events;
    }
    video.position += dt.max(0.0) * f64::from(video.speed.max(0.0));
    if video.position < video.duration {
        return events;
    }
    if video.looped {
        let wraps = (video.position / video.duration).floor();
        video.position -= wraps * video.duration;
        video.laps = video.laps.saturating_add(wraps as u64);
        events.push(VideoEvent::DidLoop);
    } else {
        video.position = video.duration;
        video.playing = false;
        events.push(VideoEvent::Ended);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(duration: f64) -> impl FnOnce(&str) -> Probe {
        move |_| {
            Probe::Ready(VideoMeta {
                duration,
                width: 64,
                height: 48,
                frame_rate: 24.0,
            })
        }
    }

    #[test]
    fn loading_is_announced_once() {
        let mut video = VideoProperties {
            asset: "asset://videos/clip.mp4".into(),
            ..Default::default()
        };
        assert!(step(&mut video, 0.1, true, |_| Probe::Pending).is_empty());
        assert_eq!(video.status, STATUS_LOADING);
        assert_eq!(
            step(&mut video, 0.1, true, loaded(2.0)),
            vec![VideoEvent::Loaded]
        );
        assert!(step(&mut video, 0.1, true, loaded(2.0)).is_empty());
        assert_eq!((video.duration, video.resolution), (2.0, [64, 48]));
        video.asset = "asset://videos/gone.mp4".into();
        let events = step(&mut video, 0.1, true, |_| Probe::Failed("missing".into()));
        assert_eq!(events, vec![VideoEvent::LoadFailed("missing".into())]);
        assert_eq!(video.duration, 0.0);
    }

    #[test]
    fn playhead_runs_wraps_and_ends() {
        let mut video = VideoProperties {
            asset: "asset://videos/clip.mp4".into(),
            playing: true,
            speed: 2.0,
            ..Default::default()
        };
        step(&mut video, 0.0, true, loaded(1.0));
        step(&mut video, 0.25, true, loaded(1.0));
        assert!((video.position - 0.5).abs() < 1e-9);
        assert_eq!(
            step(&mut video, 0.5, true, loaded(1.0)),
            vec![VideoEvent::Ended]
        );
        assert!(!video.playing && video.position == 1.0);

        video.looped = true;
        video.playing = true;
        video.cue_to(0.75);
        assert_eq!(
            step(&mut video, 0.25, true, loaded(1.0)),
            vec![VideoEvent::DidLoop]
        );
        assert!((video.position - 0.25).abs() < 1e-9);
        assert_eq!(video.laps, 1);
        assert!((video.timeline() - 1.25).abs() < 1e-9);
    }

    #[test]
    fn autoplay_waits_until_shown_and_acts_once() {
        let mut video = VideoProperties {
            asset: "asset://videos/clip.mp4".into(),
            autoplay: true,
            ..Default::default()
        };
        assert_eq!(
            step(&mut video, 0.0, false, loaded(1.0)),
            vec![VideoEvent::Loaded]
        );
        assert!(!video.playing, "a template in storage waits");
        assert_eq!(
            step(&mut video, 0.0, true, loaded(1.0)),
            vec![VideoEvent::Played]
        );
        let mut shown = VideoProperties::default();
        step(&mut shown, 0.0, true, loaded(1.0));
        shown.autoplay = true;
        step(&mut shown, 0.0, true, loaded(1.0));
        assert!(!shown.playing);
    }

    #[test]
    fn autoplay_starts_once() {
        let mut video = VideoProperties {
            asset: "asset://videos/clip.mp4".into(),
            autoplay: true,
            ..Default::default()
        };
        let events = step(&mut video, 0.0, true, loaded(1.0));
        assert_eq!(events, vec![VideoEvent::Loaded, VideoEvent::Played]);
        video.playing = false;
        assert!(step(&mut video, 0.1, true, loaded(1.0)).is_empty());
        assert!(!video.playing);
    }

    #[test]
    fn content_resolution_reports_invalid_ids() {
        assert!(resolve("").is_err());
        assert!(resolve("example://12").is_err());
        let (url, file) = if cfg!(windows) {
            ("file:///C:/Videos/clip.mp4", r"C:\Videos\clip.mp4")
        } else {
            ("file:///tmp/clip.mp4", "/tmp/clip.mp4")
        };
        assert!(matches!(
            resolve(url).unwrap(),
            asterune_media::Source::Path(path) if path == Path::new(file)
        ));
    }
}
