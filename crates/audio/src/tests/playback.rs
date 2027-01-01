use std::path::Path;

use kira::backend::Renderer;

use super::*;

struct CaptureBackend {
    renderer: Option<Renderer>,
}

impl Backend for CaptureBackend {
    type Settings = ();
    type Error = ();

    fn setup(_: (), _: usize) -> Result<(Self, u32), ()> {
        Ok((Self { renderer: None }, SAMPLE_RATE))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), ()> {
        self.renderer = Some(renderer);
        Ok(())
    }
}

impl CaptureBackend {
    fn render(&mut self, frames: usize) -> Vec<f32> {
        let renderer = self.renderer.as_mut().unwrap();
        renderer.on_start_processing();
        let mut samples = vec![0.0; frames * 2];
        renderer.process(&mut samples, 2);
        samples
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(extension: &str, streamed: bool) -> Self {
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!(
                "tone{}.{extension}",
                if streamed { "-stream" } else { "" }
            ));
        let bytes = std::fs::read(original).unwrap();
        assert_eq!(
            load_policy(bytes.len() as u64) == LoadPolicy::Streaming,
            streamed
        );
        let path = asterune_testkit::scratch_path("playback").with_extension(extension);
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn playback(path: &Path) -> SoundPlayback {
    SoundPlayback {
        id: 1,
        source: SoundSource::Path(path.to_owned()),
        volume: 0.45,
        pitch: 1.0,
        looped: true,
        time_position: 0.0,
        emitter_position: None,
        emitter_velocity: [0.0; 3],
        min_distance: 10.0,
        max_distance: 100.0,
        rolloff_mode: 0,
        group_volume: 1.0,
        effects: Vec::new(),
        group: None,
        start_at: None,
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .map(|sample| sample.abs())
        .fold(0.0, f32::max)
}

fn render(output: &mut AudioOutput<CaptureBackend>, seconds: f32) -> Vec<f32> {
    let mut samples = Vec::new();
    let frames = (seconds * SAMPLE_RATE as f32).ceil() as usize;
    for count in (0..frames).step_by(256) {
        samples.extend(
            output
                .manager
                .backend_mut()
                .render((frames - count).min(256)),
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    samples
}

fn assert_no_decoder_errors(output: &mut AudioOutput<CaptureBackend>) {
    let Some((Playing::File(handle), _)) = output.sounds.get_mut(&1) else {
        panic!("large file must have a streaming handle");
    };
    assert_eq!(handle.pop_error(), None);
}

#[test]
fn common_formats_render_from_memory_and_stream_across_loop_boundary() {
    for extension in ["wav", "flac", "mp3", "ogg"] {
        for streamed in [false, true] {
            let fixture = Fixture::new(extension, streamed);
            let mut output =
                AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
            output.play_sound(playback(&fixture.0));
            assert!(
                matches!(output.sounds.get(&1), Some((Playing::File(_), _))) == streamed,
                "wrong playback policy for {extension}, streamed={streamed}"
            );
            let samples = render(&mut output, 0.8);
            if streamed {
                assert_no_decoder_errors(&mut output);
            }
            assert!(
                peak(&samples) > 0.01,
                "silent {extension}, streamed={streamed}"
            );
            assert!(
                peak(&samples[samples.len() * 3 / 4..]) > 0.01,
                "{extension} failed to loop, streamed={streamed}"
            );
        }
    }
}

#[test]
fn streamed_files_finish_without_decoder_errors() {
    for extension in ["wav", "flac", "mp3", "ogg"] {
        let fixture = Fixture::new(extension, true);
        let mut output = AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
        let mut sound = playback(&fixture.0);
        sound.looped = false;
        output.play_sound(sound);
        let samples = render(&mut output, 0.8);
        assert_no_decoder_errors(&mut output);
        assert!(peak(&samples) > 0.01, "silent {extension}");
        assert_eq!(
            peak(&samples[samples.len() * 3 / 4..]),
            0.0,
            "{extension} did not finish"
        );
        let Some((Playing::File(handle), _)) = output.sounds.get(&1) else {
            panic!("missing streaming sound");
        };
        assert_eq!(handle.state(), PlaybackState::Stopped);
    }
}

#[test]
fn streaming_supports_scheduling_seek_updates_pause_and_stop() {
    let fixture = Fixture::new("flac", true);
    let mut output = AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
    let mut sound = playback(&fixture.0);
    sound.time_position = 0.1;
    sound.start_at = Some(output.started.elapsed().as_secs_f64() + 0.1);
    sound.pitch = 1.25;
    output.apply(AudioCommand::SoundPlay(sound.clone()));
    let Some((Playing::File(handle), _)) = output.sounds.get(&1) else {
        panic!("missing streaming sound");
    };
    assert!((handle.position() - 0.1).abs() < 0.001);
    assert_eq!(
        peak(&render(&mut output, 0.04)),
        0.0,
        "scheduled sound started early"
    );
    assert!(peak(&render(&mut output, 0.15)) > 0.01);

    output.apply(AudioCommand::SoundUpdate(SoundUpdate {
        id: 1,
        volume: 0.0,
        pitch: 2.0,
        emitter_position: None,
        emitter_velocity: [0.0; 3],
        min_distance: 10.0,
        max_distance: 100.0,
        rolloff_mode: 0,
        group_volume: 1.0,
        effects: Vec::new(),
    }));
    render(&mut output, 0.04);
    assert_eq!(
        peak(&render(&mut output, 0.04)),
        0.0,
        "volume update was ignored"
    );
    output.apply(AudioCommand::SoundPause(1));
    render(&mut output, 0.04);
    assert_no_decoder_errors(&mut output);
    let Some((Playing::File(handle), _)) = output.sounds.get(&1) else {
        panic!("missing paused sound");
    };
    assert_eq!(handle.state(), PlaybackState::Paused);

    sound.start_at = None;
    output.apply(AudioCommand::SoundPlay(sound));
    assert!(
        peak(&render(&mut output, 0.05)) > 0.01,
        "restarted sound is silent"
    );
    assert_no_decoder_errors(&mut output);
    output.apply(AudioCommand::SoundStop(1));
    render(&mut output, 0.04);
    assert!(!output.sounds.contains_key(&1));
    assert_eq!(
        peak(&render(&mut output, 0.04)),
        0.0,
        "stopped sound is audible"
    );
}

#[test]
fn streamed_files_follow_sound_group_volume() {
    let fixture = Fixture::new("ogg", true);
    let mut output = AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
    let mut group = GroupSettings {
        id: 42,
        parent: None,
        volume: 0.0,
        send: None,
        duck: None,
        effects: Vec::new(),
    };
    output.set_groups(vec![group.clone()]);
    let mut sound = playback(&fixture.0);
    sound.group = Some(42);
    output.play_sound(sound);
    assert!(matches!(
        output.sounds.get(&1),
        Some((Playing::File(_), true))
    ));
    assert_eq!(peak(&render(&mut output, 0.05)), 0.0);
    group.volume = 1.0;
    output.set_groups(vec![group]);
    assert!(
        peak(&render(&mut output, 0.1)) > 0.01,
        "group volume did not unmute file"
    );
    assert_no_decoder_errors(&mut output);
}

#[test]
fn flac_trims_overstated_length() {
    let fixture = Fixture::new("flac", true);
    let mut bytes = std::fs::read(&fixture.0).unwrap();
    let field = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
    let mask = (1u64 << 36) - 1;
    let frames = field & mask;
    bytes[18..26].copy_from_slice(&((field & !mask) | (frames * 3)).to_be_bytes());
    std::fs::write(&fixture.0, bytes).unwrap();
    let duration = probe_file(&fixture.0).unwrap().duration_seconds.unwrap();
    assert!(
        (duration - 0.5).abs() < 0.001,
        "untrusted header duration: {duration}"
    );
    let mut output = AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
    let mut sound = playback(&fixture.0);
    sound.time_position = 0.45;
    output.play_sound(sound);
    let samples = render(&mut output, 0.3);
    assert_no_decoder_errors(&mut output);
    assert!(
        peak(&samples[samples.len() / 2..]) > 0.01,
        "incorrect length broke loop"
    );
}

#[test]
#[ignore = "set ASTERUNE_TEST_AUDIO_FILE to a local music file"]
fn supplied_music_file_renders_and_loops() {
    let path = PathBuf::from(asterune_env::TEST_AUDIO_FILE.os().expect("audio file path"));
    let duration = probe_file(&path).unwrap().duration_seconds.unwrap();
    assert!(duration > 2.0);
    let mut output = AudioOutput::<CaptureBackend>::with_backend(Instant::now(), ()).unwrap();
    let mut sound = playback(&path);
    output.play_sound(sound.clone());
    let samples = render(&mut output, 2.0);
    assert!(peak(&samples) > 0.001, "music introduction is silent");
    assert_no_decoder_errors(&mut output);
    sound.time_position = (duration - 0.25) as f32;
    output.play_sound(sound);
    let samples = render(&mut output, 2.0);
    assert!(
        peak(&samples[samples.len() / 4..]) > 0.001,
        "music did not loop"
    );
    assert_no_decoder_errors(&mut output);
    eprintln!(
        "Rendered {} ({duration:.1}s): introduction and loop are audible",
        path.display()
    );
}
