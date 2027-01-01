use super::*;

fn channel(name: &str, pixels: usize) -> (FrameChannel, FrameChannel, PathBuf) {
    let path = std::env::temp_dir().join(format!("asterune-frames-{name}-{}", std::process::id()));
    let studio = FrameChannel::create(&path, pixels).unwrap();
    let game = FrameChannel::open(&path).unwrap();
    (studio, game, path)
}

fn rows(width: u32, height: u32, value: u8) -> Vec<u8> {
    (0..height as usize)
        .flat_map(|y| vec![value.wrapping_add(y as u8); width as usize * 4])
        .collect()
}

fn write(game: &mut FrameChannel, width: u32, height: u32, value: u8) -> bool {
    game.write_rows(
        width,
        height,
        7,
        &rows(width, height, value),
        width as usize * 4,
    )
}

#[test]
fn frames_cross_newest_first() {
    let (studio, mut game, path) = channel("cross", 64 * 64);
    assert_eq!(studio.read_newer(), None, "nothing written yet");
    assert!(write(&mut game, 4, 2, 10));
    assert!(write(&mut game, 3, 3, 20));
    let frame = studio.read_newer().expect("a frame");
    assert_eq!(
        (
            frame.info.serial,
            frame.info.width,
            frame.info.height,
            frame.info.began
        ),
        (2, 3, 3, 7)
    );
    assert!(frame.info.written > 0 && frame.info.written <= clock_nanos());
    assert_eq!(frame.pixels.len(), 3 * 3 * 4);
    assert_eq!(&frame.pixels[..12], &[20; 12]);
    assert_eq!(&frame.pixels[12..24], &[21; 12]);
    assert_eq!(studio.read_newer(), None, "no newer one");
    assert_eq!(game.taken(), 2, "the game sees what Studio took");
    for value in 0..10 {
        assert!(write(&mut game, 8, 8, value));
    }
    let frame = studio.read_newer().expect("the newest");
    assert_eq!(frame.info.serial, 12);
    assert_eq!(frame.pixels[0], 9);
    let _ = std::fs::remove_file(path);
}

#[test]
fn padded_rows_are_written_without_padding() {
    let (studio, mut game, path) = channel("padded", 64 * 64);
    let mut padded = vec![0xee; 3 * 32];
    for y in 0..3 {
        padded[y * 32..y * 32 + 8].fill(y as u8 + 1);
    }
    assert!(game.write_rows(2, 3, 0, &padded, 32));
    let frame = studio.read_newer().expect("a frame");
    assert_eq!(frame.pixels, [[1u8; 8], [2; 8], [3; 8]].concat());
    assert!(!game.write_rows(2, 3, 0, &padded[..40], 32), "short rows");
    let _ = std::fs::remove_file(path);
}

#[test]
fn displayed_frame_is_not_overwritten() {
    let (studio, mut game, path) = channel("claim", 64 * 64);
    assert!(write(&mut game, 4, 4, 1));
    let shown = studio.take_newer().expect("a frame");
    for value in 2..40 {
        assert!(write(&mut game, 4, 4, value), "a free slot for {value}");
        let held = studio.with_shown(|info, pixels| (info, pixels[0])).unwrap();
        assert_eq!(held, (shown, 1));
    }
    assert_eq!(studio.take_newer().map(|info| info.serial), Some(39));
    assert_eq!(studio.with_shown(|_, pixels| pixels[0]), Some(39));
    let _ = std::fs::remove_file(path);
}

#[test]
fn concurrent_frame_reads_are_atomic() {
    let (studio, mut game, path) = channel("race", 256 * 256);
    let writer = std::thread::spawn(move || {
        for value in 0..20_000u32 {
            let value = (value % 251) as u8;
            let frame = vec![value; 64 * 64 * 4];
            game.write_rows(64, 64, u64::from(value), &frame, 64 * 4);
        }
    });
    let mut seen = 0;
    while !writer.is_finished() || seen == 0 {
        if studio.take_newer().is_some() {
            seen += 1;
            studio.with_shown(|info, pixels| {
                let value = info.began as u8;
                assert!(
                    pixels.iter().all(|byte| *byte == value),
                    "frame {} torn",
                    info.serial
                );
            });
        }
    }
    writer.join().unwrap();
    assert!(seen > 0);
    let _ = std::fs::remove_file(path);
}

#[test]
fn active_reader_prevents_frame_reuse() {
    let (studio, mut game, path) = channel("borrow", 64 * 64);
    let studio = std::sync::Arc::new(studio);
    assert!(write(&mut game, 4, 4, 1));
    studio.take_newer().expect("a frame");
    let (entered, reading) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let reader = {
        let studio = studio.clone();
        std::thread::spawn(move || {
            studio
                .with_shown(|info, pixels| {
                    entered.send(()).unwrap();
                    released.recv().unwrap();
                    (info.serial, pixels[0])
                })
                .unwrap()
        })
    };
    reading.recv().unwrap();
    assert!(write(&mut game, 4, 4, 2));
    assert!(write(&mut game, 4, 4, 3));
    let taker = {
        let studio = studio.clone();
        std::thread::spawn(move || studio.take_newer().map(|info| info.serial))
    };
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert!(write(&mut game, 4, 4, 4));
    release.send(()).unwrap();
    assert_eq!(reader.join().unwrap(), (1, 1), "metadata and pixels agree");
    assert!(taker.join().unwrap().is_some());
    let _ = std::fs::remove_file(path);
}

#[test]
fn game_restart_preserves_channel_serial() {
    let (studio, mut game, path) = channel("again", 64 * 64);
    assert!(write(&mut game, 4, 4, 1));
    assert!(write(&mut game, 4, 4, 2));
    assert_eq!(studio.take_newer().map(|info| info.serial), Some(2));
    drop(game);
    let mut again = FrameChannel::open(&path).unwrap();
    assert!(write(&mut again, 4, 4, 3));
    assert_eq!(studio.take_newer().map(|info| info.serial), Some(3));
    assert_eq!(studio.with_shown(|_, pixels| pixels[0]), Some(3));
    let _ = std::fs::remove_file(path);
}

#[test]
fn studio_controls_frame_rate() {
    let (studio, game, path) = channel("pace", 16 * 16);
    assert_eq!(game.interval(), None);
    assert_eq!(game.next_take(), None);
    studio.set_next_take(Some(1234));
    assert_eq!(game.next_take(), Some(1234));
    studio.set_interval(Some(std::time::Duration::from_micros(6944)));
    assert_eq!(
        game.interval(),
        Some(std::time::Duration::from_micros(6944))
    );
    studio.set_interval(None);
    assert_eq!(game.interval(), None);
    let _ = std::fs::remove_file(path);
}

#[test]
fn channel_rejects_empty_and_oversized_frames() {
    let (studio, mut game, path) = channel("large", 16 * 16);
    assert!(game.max_pixels() >= 16 * 16);
    assert!(!write(&mut game, 2048, 2048, 0));
    assert!(!write(&mut game, 0, 10, 0));
    assert_eq!(studio.read_newer(), None);
    let _ = std::fs::remove_file(path);
}

#[test]
fn channel_rejects_invalid_file() {
    let path = std::env::temp_dir().join(format!("asterune-frames-bad-{}", std::process::id()));
    std::fs::write(&path, vec![0u8; 8192]).unwrap();
    assert!(FrameChannel::open(&path).is_err());
    let _ = std::fs::remove_file(path);
}

#[test]
fn input_lines_read_back() {
    take_inputs();
    let events = vec![
        EmbedInput::Key {
            code: "KeyW".into(),
            pressed: true,
            repeat: false,
            text: Some("w".into()),
        },
        EmbedInput::PointerMove { x: 10.0, y: 20.0 },
        EmbedInput::Button {
            button: 1,
            pressed: true,
        },
        EmbedInput::Wheel {
            x: 0.0,
            y: 1.0,
            pixels: false,
        },
        EmbedInput::Motion { dx: 2.0, dy: -1.0 },
        EmbedInput::Focus { focused: false },
        EmbedInput::Resize {
            width: 800,
            height: 600,
            scale: 1.5,
        },
    ];
    assert!(receive(&input_line(&events)));
    assert!(!receive("{\"inspect\":{}}"));
    assert_eq!(take_inputs(), events);
}

#[test]
fn config_round_trips() {
    let config = EmbedConfig {
        frames: PathBuf::from("/dev/shm/x"),
        width: 1280,
        height: 720,
        scale: 1.25,
    };
    assert_eq!(
        serde_json::from_str::<EmbedConfig>(&config.to_json()).unwrap(),
        config
    );
}

#[test]
fn frame_fits_channel_and_texture_atlas() {
    assert_eq!(fit_frame(1600, 900, 3840 * 2160), (1600, 900));
    let (width, height) = fit_frame(4800, 1200, 3840 * 2160);
    assert!(width <= MAX_SIDE && height <= MAX_SIDE);
    assert_eq!(width / height, 4, "its shape kept");
    let (width, height) = fit_frame(4000, 3000, 2_000_000);
    assert!(width as usize * height as usize <= 2_000_000);
    assert!(fit_frame(4, 4, 0) == (16, 16));
}

#[test]
fn overwritten_frame_releases_restored_claim() {
    for written_over in [false, true] {
        let (studio, mut game, path) = channel(&format!("restore-{written_over}"), 16 * 16);
        assert!(write(&mut game, 4, 4, 1));
        let first = studio.take_newer().expect("the first frame");
        let shown_slot = studio.shown.lock().unwrap().unwrap().slot;
        assert!(write(&mut game, 4, 4, 2));
        let newer = (studio.word(LATEST).load(Ordering::Relaxed) & 0xff) as usize;
        assert_ne!(newer, shown_slot);
        let sequence = studio.slot_word(newer, 0);
        sequence.store(sequence.load(Ordering::Relaxed) | 1, Ordering::SeqCst);
        if written_over {
            let shown = studio.slot_word(shown_slot, 0);
            shown.store(shown.load(Ordering::Relaxed) + 2, Ordering::SeqCst);
        }
        assert_eq!(studio.take_newer(), None, "the newer one is being written");
        if written_over {
            assert_eq!(studio.shown(), None, "not read while it may be written");
            assert_eq!(studio.word(CLAIM).load(Ordering::SeqCst), 0);
        } else {
            assert_eq!(studio.shown(), Some(first), "still whole: kept");
            assert_eq!(
                studio.word(CLAIM).load(Ordering::SeqCst),
                shown_slot as u64 + 1,
                "and claimed again"
            );
        }
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn channel_creation_allocates_storage() {
    let path = std::env::temp_dir().join(format!("asterune-frames-whole-{}", std::process::id()));
    let channel = FrameChannel::create(&path, 256 * 256).unwrap();
    let length = std::fs::metadata(&path).unwrap().len() as usize;
    assert!(length >= HEADER + SLOTS * channel.max_pixels() * 4);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let blocks = std::fs::metadata(&path).unwrap().blocks() as usize * 512;
        assert!(
            blocks >= length,
            "not sparse: {blocks} of {length} bytes allocated"
        );
    }
    drop(channel);
    let _ = std::fs::remove_file(path);
}
