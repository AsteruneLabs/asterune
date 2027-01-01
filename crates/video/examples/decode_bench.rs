use std::path::PathBuf;
use std::time::{Duration, Instant};

use asterune_video::{PlayerState, Status, VideoPlayer};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().expect("a video file"));
    let width: Option<u32> = args.next().and_then(|arg| arg.parse().ok());
    let opened = Instant::now();
    let mut player = VideoPlayer::open(path);
    let info = loop {
        match player.status() {
            Status::Ready(info) => break info,
            Status::Failed(error) => panic!("{error}"),
            Status::Loading => std::thread::sleep(Duration::from_millis(1)),
        }
    };
    println!(
        "{} {}x{} {:.2} fps, {:.2} s, {:?} / {:?}, opened in {:?}",
        info.format,
        info.width,
        info.height,
        info.frame_rate,
        info.duration,
        info.video_codec,
        info.audio_codec,
        opened.elapsed()
    );
    if let Some(width) = width {
        let height = width * info.height / info.width.max(1);
        player.set_output_size(Some((width, height)));
    }
    let started = Instant::now();
    let step = 1.0 / info.frame_rate.max(1.0);
    let mut time = 0.0;
    let mut frames = 0;
    while time < info.duration - step {
        player.update(PlayerState {
            time,
            playing: true,
            ..Default::default()
        });
        loop {
            if let Some(frame) = player.frame(time)
                && frame.pts > time - step * 0.5
            {
                break;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        frames += 1;
        time += step;
        if frames % 30 == 0 {
            eprintln!(
                "  {frames} frames, {:.1} s",
                started.elapsed().as_secs_f64()
            );
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "{frames} frames in {elapsed:.2} s: {:.1} fps ({:.2}x real time)",
        frames as f64 / elapsed,
        info.duration / elapsed
    );
}
