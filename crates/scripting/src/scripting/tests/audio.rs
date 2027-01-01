use crate::instance::InstanceComponent;
use crate::place;
use crate::scripting::tests::{host, run_checked};

#[test]
fn scripts_schedule_and_route_sounds() {
    let (world, host) = host();
    world.borrow_mut().set_audio_time(12.5);
    run_checked(
        &host,
        r#"
        local Audio = game:GetService("Audio")
        assert(Audio:GetAudioTime() == 12.5)

        -- A tone the script computed, as a buffer of floats.
        local rate = 8000
        local samples = buffer.create(rate * 4)
        for i = 0, rate - 1 do
            buffer.writef32(samples, i * 4, math.sin(i / rate * 440 * 2 * math.pi) * 0.5)
        end
        local tone = Instance.new("Sound", world)
        tone:SetPcm(samples, rate)
        assert(math.abs(tone.Duration - 1) < 1e-6, tone.Duration)
        tone:PlayAt(Audio:GetAudioTime() + 0.25)
        assert(tone.Playing)
        assert(not pcall(function() tone:SetPcm(samples, 100) end), "sample rates are checked")
        assert(not pcall(function() tone:SetPcm(buffer.create(5), 8000) end), "whole floats only")
        tone:SetPcm({ 0, 0.5, -0.5, 1, 2 }, 8000, 1)

        -- A stream the script keeps feeding.
        local voice = Instance.new("Sound", world)
        local stream = voice:CreateStream(16000, 2)
        assert(stream.SampleRate == 16000 and stream.Channels == 2)
        local queued = stream:Push({ 0.1, 0.1, 0.2, 0.2 })
        assert(queued > 0)
        stream:Clear()
        voice:Play()

        -- Buses: music ducks under dialogue; both send to a reverb return.
        local music = Instance.new("SoundGroup", Audio)
        local dialogue = Instance.new("SoundGroup", Audio)
        local reverb = Instance.new("SoundGroup", Audio)
        music.DuckedBy = dialogue
        music.DuckAmount = 0.8
        music.SendTo = reverb
        music.SendLevel = 2
        assert(music.SendLevel == 1, "send levels are 0..1")
        assert(music.DuckedBy == dialogue and music.SendTo == reverb)
        assert(not pcall(function() music.SendTo = music end), "not to itself")
        assert(not pcall(function() music.DuckedBy = tone end), "only to a SoundGroup")
        voice.SoundGroup = dialogue
        "#,
        "audio",
    );
    let world = world.borrow();
    let sounds: Vec<_> = world
        .instances()
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Sound(sound) => Some(sound.clone()),
            _ => None,
        })
        .collect();
    assert!(sounds.iter().any(|sound| sound.play_at == Some(12.75)));
    assert!(
        sounds
            .iter()
            .any(|sound| sound.pcm.as_ref().is_some_and(|pcm| pcm.samples.len() == 5))
    );
    assert!(sounds.iter().any(|sound| sound.stream.is_some()));
    let saved = place::save_place(world.instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let music = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::SoundGroup(group) if group.ducked_by.is_some() => {
                Some(group.clone())
            }
            _ => None,
        })
        .expect("the routing is saved");
    assert_eq!(music.duck_amount, 0.8);
    assert!(music.send_to.is_some());
}
