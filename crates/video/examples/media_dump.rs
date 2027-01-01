fn main() {
    let path = std::path::PathBuf::from(std::env::args().nth(1).expect("a video file"));
    let media = asterune_video::Media::open(&path).expect("readable");
    println!("{} duration {:.3}", media.format, media.duration);
    if let Some(video) = &media.video {
        let keyframes = video
            .samples
            .iter()
            .filter(|sample| sample.keyframe)
            .count();
        println!(
            "video {:?} {}x{}: {} samples, {keyframes} keyframes",
            video.info.codec,
            video.info.width,
            video.info.height,
            video.samples.len()
        );
        for sample in video.samples.iter().take(8) {
            println!("  {sample:?}");
        }
    }
    if let Some(audio) = &media.audio {
        println!(
            "audio {:?} {} Hz x{}: {} samples",
            audio.info.codec,
            audio.info.sample_rate,
            audio.info.channels,
            audio.samples.len()
        );
        for sample in audio.samples.iter().take(3) {
            println!("  {sample:?}");
        }
    }
}
