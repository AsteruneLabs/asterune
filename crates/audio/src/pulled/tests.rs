use kira::info::MockInfoBuilder;

use super::*;
use crate::codec::Origin;

const RATE: u32 = 8_000;

fn ramp(frames: usize) -> SymphoniaStreamDecoder {
    let data: Vec<u8> = (0..frames)
        .flat_map(|index| (index as i16 + 1).to_le_bytes())
        .collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    SymphoniaStreamDecoder::open(&Origin::Memory(wav.into())).unwrap()
}

fn play(sound: &mut dyn Sound, count: usize) -> Vec<i32> {
    let mut out = vec![Frame::ZERO; count];
    let info = MockInfoBuilder::new().build();
    for block in out.chunks_mut(128) {
        sound.process(block, 1.0 / f64::from(RATE), &info);
    }
    out.iter()
        .map(|frame| (frame.left * 32_768.0).round() as i32)
        .collect()
}

#[track_caller]
fn assert_frames(played: &[i32], expected: impl Iterator<Item = i32>) {
    let wrong = played
        .iter()
        .copied()
        .zip(expected)
        .enumerate()
        .find(|(_, (played, expected))| played != expected);
    assert_eq!(wrong, None, "(frame, (played, expected))");
}

#[test]
fn plays_every_frame_once_then_finishes() {
    let (mut sound, handle) = PulledSoundData::from_decoder(ramp(5_000))
        .into_sound()
        .unwrap();
    assert_frames(&play(&mut *sound, 5_000), 1..);
    assert!(play(&mut *sound, 64)[1..].iter().all(|sample| *sample == 0));
    assert!(sound.finished());
    assert_eq!(handle.state(), PlaybackState::Stopped);
    assert_eq!(handle.pop_error(), None);
}

#[test]
fn loop_continues_from_first_frame() {
    let data = PulledSoundData::from_decoder(ramp(3_000)).loop_region(..);
    let (mut sound, _) = data.into_sound().unwrap();
    assert_frames(
        &play(&mut *sound, 7_000),
        (0..).map(|index| index % 3_000 + 1),
    );
    assert!(!sound.finished());
}

#[test]
fn start_position_and_delay_are_kept() {
    let data = PulledSoundData::from_decoder(ramp(5_000))
        .start_position(0.25)
        .start_time(StartTime::Delayed(Duration::from_millis(125)));
    let (mut sound, _) = data.into_sound().unwrap();
    let played = play(&mut *sound, 1_500);
    assert!(played[..999].iter().all(|sample| *sample == 0));
    let first = played.iter().position(|sample| *sample != 0).unwrap();
    assert!((1_000..=1_001).contains(&first), "{first}");
    assert_eq!(played[first..first + 3], [2_001, 2_002, 2_003]);
}

#[test]
fn rate_and_volume_follow_handle() {
    let (mut sound, handle) = PulledSoundData::from_decoder(ramp(5_000))
        .into_sound()
        .unwrap();
    handle.set_playback_rate(PlaybackRate(2.0), Tween::default());
    let played = play(&mut *sound, 1_000);
    assert_eq!(played[999] - played[998], 2);
    handle.set_volume(Decibels::SILENCE, Tween::default());
    play(&mut *sound, 128);
    assert!(play(&mut *sound, 128).iter().all(|sample| *sample == 0));
    handle.set_volume(Decibels::IDENTITY, Tween::default());
    play(&mut *sound, 128);
    handle.pause(Tween::default());
    assert!(play(&mut *sound, 128).iter().all(|sample| *sample == 0));
    assert!(!sound.finished());
    handle.stop(Tween::default());
    assert!(sound.finished());
}
