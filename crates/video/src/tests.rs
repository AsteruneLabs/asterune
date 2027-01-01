use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures")).join(name)
}

const PLAYABLE: [&str; 5] = [
    "h264-aac.mp4",
    "h264-fragmented.mp4",
    "av1-opus.webm",
    "av1-10bit-vorbis.mkv",
    "av1-aac.mp4",
];

fn centre(frame: &Frame) -> [u8; 4] {
    let at = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
    frame.pixels[at..at + 4].try_into().unwrap()
}

fn is_red(pixel: [u8; 4]) -> bool {
    pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60
}

fn is_blue(pixel: [u8; 4]) -> bool {
    pixel[2] > 200 && pixel[0] < 60 && pixel[1] < 60
}

#[test]
fn every_fixture_indexes_frames_and_keyframes() {
    for name in PLAYABLE {
        let media = Media::open(&fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let video = media.video.as_ref().expect("pictures");
        assert_eq!((video.info.width, video.info.height), (64, 48), "{name}");
        assert_eq!(video.samples.len(), 24, "{name}");
        let mut times: Vec<f64> = video.samples.iter().map(|sample| sample.pts).collect();
        times.sort_by(f64::total_cmp);
        let lead = if name == "h264-fragmented.mp4" {
            2.0 / 24.0
        } else {
            0.0
        };
        for (index, time) in times.iter().enumerate() {
            let expected = lead + index as f64 / 24.0;
            assert!(
                (time - expected).abs() < 0.002,
                "{name}: frame {index} at {time}"
            );
        }
        let keyframes: Vec<f64> = video
            .samples
            .iter()
            .filter(|sample| sample.keyframe)
            .map(|sample| sample.pts)
            .collect();
        assert!(
            keyframes.len() >= 2 && (keyframes[0] - lead).abs() < 0.002,
            "{name}: {keyframes:?}"
        );
        assert!(
            (media.duration - 1.0).abs() < 0.1,
            "{name}: {}",
            media.duration
        );
        let audio = media.audio.as_ref().expect("sound");
        assert!(!audio.samples.is_empty(), "{name}");
        assert_eq!(audio.info.sample_rate, 48_000, "{name}");
    }
}

#[test]
fn probing_names_codecs_and_sound() {
    let info = probe(fixture("h264-aac.mp4")).unwrap();
    assert_eq!(info.video_codec.as_deref(), Some("H.264"));
    assert_eq!(info.audio_codec.as_deref(), Some("AAC"));
    assert_eq!(
        info.audio,
        Some(AudioFormat {
            sample_rate: 48_000,
            channels: 2
        })
    );
    assert!((info.frame_rate - 24.0).abs() < 0.5, "{}", info.frame_rate);
    let info = probe(fixture("av1-opus.webm")).unwrap();
    assert_eq!(info.format, "WebM");
    assert_eq!(info.video_codec.as_deref(), Some("AV1"));
    assert_eq!(
        info.audio,
        Some(AudioFormat {
            sample_rate: 48_000,
            channels: 1
        })
    );
    assert!(info.warnings.is_empty(), "{:?}", info.warnings);
}

#[test]
fn still_frame_color_matches_timestamp() {
    for name in PLAYABLE {
        let red = still(fixture(name), 0.2, 64).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(is_red(centre(&red)), "{name} at 0.2: {:?}", centre(&red));
        let blue = still(fixture(name), 0.8, 32).unwrap();
        assert!(is_blue(centre(&blue)), "{name} at 0.8: {:?}", centre(&blue));
        assert_eq!((blue.width, blue.height), (32, 24), "{name}");
    }
}

#[test]
fn unsupported_and_corrupt_files_report_reason() {
    let error = probe(fixture("vp9.webm")).unwrap_err();
    assert!(
        matches!(&error, VideoError::Unsupported(message) if message.contains("VP9")),
        "{error}"
    );
    let dir = asterune_testkit::scratch("video-damaged");
    let garbage = dir.join("garbage.mp4");
    std::fs::write(&garbage, b"this is not a video at all").unwrap();
    assert!(probe(&garbage).is_err());
    for name in ["h264-aac.mp4", "av1-opus.webm"] {
        let bytes = std::fs::read(fixture(name)).unwrap();
        for cut in (0..bytes.len()).step_by(97) {
            let path = dir.join(format!("cut-{cut}-{name}"));
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let _ = probe(&path);
            let _ = still(&path, 0.5, 16);
        }
    }
}

fn wait_ready(player: &VideoPlayer) -> Arc<VideoInfo> {
    let started = Instant::now();
    loop {
        match player.status() {
            Status::Ready(info) => return info,
            Status::Failed(error) => panic!("failed: {error}"),
            Status::Loading => {}
        }
        assert!(started.elapsed() < Duration::from_secs(10), "never loaded");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn frame_at(player: &mut VideoPlayer, time: f64) -> Arc<Frame> {
    let started = Instant::now();
    loop {
        if let Some(frame) = player.frame(time)
            && frame.pts <= time + 1e-3
            && (frame.pts > time - 1.0 / 24.0 - 1e-3 || (frame.pts < 1e-6 && time < 0.13))
        {
            return frame;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no frame at {time}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn player_follows_playhead_and_seeks() {
    for name in PLAYABLE {
        let mut player = VideoPlayer::open(fixture(name));
        let info = wait_ready(&player);
        assert!((info.duration - 1.0).abs() < 0.1);
        player.update(PlayerState {
            time: 0.1,
            playing: true,
            ..Default::default()
        });
        assert!(is_red(centre(&frame_at(&mut player, 0.1))), "{name}");
        for time in [0.2, 0.3, 0.6, 0.7] {
            player.update(PlayerState {
                time,
                playing: true,
                ..Default::default()
            });
            let frame = frame_at(&mut player, time);
            let colour = centre(&frame);
            assert!(
                if time < 0.5 {
                    is_red(colour)
                } else {
                    is_blue(colour)
                },
                "{name} at {time}"
            );
        }
        player.update(PlayerState {
            time: 0.05,
            ..Default::default()
        });
        assert!(is_red(centre(&frame_at(&mut player, 0.05))), "{name}");
    }
}

#[test]
fn looping_player_decodes_through_wrap() {
    let mut player = VideoPlayer::open(fixture("av1-opus.webm"));
    let info = wait_ready(&player);
    let duration = info.duration;
    for time in [
        duration - 0.1,
        duration + 0.05,
        duration + 0.2,
        2.0 * duration + 0.7,
    ] {
        player.update(PlayerState {
            time,
            playing: true,
            looped: true,
            ..Default::default()
        });
        let frame = frame_at(&mut player, time);
        let within = time % duration;
        let colour = centre(&frame);
        assert!(
            if within < 0.5 {
                is_red(colour)
            } else {
                is_blue(colour)
            },
            "at {time} ({within}): {colour:?}"
        );
    }
}

#[test]
fn decoded_frames_fit_draw_bounds() {
    let mut player = VideoPlayer::open(fixture("h264-aac.mp4"));
    wait_ready(&player);
    player.set_output_size(Some((20, 15)));
    player.update(PlayerState {
        time: 0.3,
        ..Default::default()
    });
    let frame = frame_at(&mut player, 0.3);
    assert_eq!((frame.width, frame.height), (24, 18));
}

#[derive(Default)]
struct TestSink {
    samples: Mutex<Vec<f32>>,
    played: Mutex<f64>,
}

impl AudioSink for TestSink {
    fn push(&self, samples: &[f32]) {
        self.samples.lock().unwrap().extend_from_slice(samples);
    }

    fn clear(&self) {
        self.samples.lock().unwrap().clear();
    }

    fn queued_seconds(&self) -> f64 {
        let pushed = self.samples.lock().unwrap().len() as f64 / 48_000.0;
        (pushed - *self.played.lock().unwrap()).max(0.0)
    }

    fn played_seconds(&self) -> f64 {
        *self.played.lock().unwrap()
    }
}

#[test]
fn audio_starts_at_playhead_with_expected_tone() {
    for name in [
        "h264-fragmented.mp4",
        "av1-opus.webm",
        "av1-10bit-vorbis.mkv",
        "av1-aac.mp4",
    ] {
        let mut player = VideoPlayer::open(fixture(name));
        let info = wait_ready(&player);
        let format = info
            .audio
            .unwrap_or_else(|| panic!("{name}: {:?}", info.warnings));
        assert_eq!(format.channels, 1, "{name}");
        let sink = Arc::new(TestSink::default());
        player.set_audio_sink(Some(sink.clone()));
        let started = Instant::now();
        let start = 0.25;
        let mut time = start;
        while time < 0.85 {
            player.update(PlayerState {
                time,
                playing: true,
                ..Default::default()
            });
            let _ = player.frame(time);
            std::thread::sleep(Duration::from_millis(5));
            *sink.played.lock().unwrap() = time - start;
            time += 0.005;
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{name} stalled"
            );
        }
        let samples = sink.samples.lock().unwrap().clone();
        let seconds = samples.len() as f64 / 48_000.0;
        assert!(seconds > 0.5, "{name}: only {seconds} s of sound");
        let steady = &samples[4800..samples.len().min(4800 + 14_400)];
        let crossings = steady
            .windows(2)
            .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
            .count() as f64;
        let rate = crossings / (steady.len() as f64 / 48_000.0);
        assert!(
            (rate - 880.0).abs() < 60.0,
            "{name}: {rate} crossings a second"
        );
        let loudness = (steady.iter().map(|s| s * s).sum::<f32>() / steady.len() as f32).sqrt();
        assert!(loudness > 0.07, "{name}: rms {loudness}");
    }
}

#[test]
fn decoder_flushes_buffered_final_frames() {
    for name in PLAYABLE {
        let media = Media::open(&fixture(name)).unwrap();
        let track = media.video.as_ref().unwrap();
        let mut decoder = decode::video_decoder(&track.info).unwrap();
        let mut file = std::fs::File::open(fixture(name)).unwrap();
        let mut times = Vec::new();
        for sample in &track.samples {
            let data = media::read_sample(&mut file, sample).unwrap();
            decoder.send(&data, sample.pts, sample.keyframe).unwrap();
            while let Some(picture) = decoder.receive() {
                times.push(picture.pts);
            }
        }
        decoder.drain().unwrap();
        while let Some(picture) = decoder.receive() {
            times.push(picture.pts);
        }
        assert_eq!(times.len(), 24, "{name}: {times:?}");
        assert!(
            times.windows(2).all(|pair| pair[0] < pair[1]),
            "{name}: {times:?}"
        );
    }
}
