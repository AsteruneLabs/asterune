use std::time::{Duration, Instant};

use crate::instance::InstanceComponent;
use crate::place;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::tests::{host, run_checked};

fn clip(name: &str) -> String {
    let path = format!(
        "{}/../video/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let path = path.replace('\\', "/");
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("file://{slash}{path}")
}

fn step_until(host: &ScriptHost, condition: &str) {
    let started = Instant::now();
    loop {
        host.step(0.0);
        host.run(
            &format!("if not ({condition}) then error('not yet') end"),
            "check",
        )
        .unwrap();
        let met = !host
            .drain_logs()
            .iter()
            .any(|log| log.level == ScriptLogLevel::Error);
        if met {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "never true: {condition}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn video_loads_plays_loops_and_ends() {
    let (_world, host) = host();
    run_checked(
        &host,
        &format!(
            r#"
            local gui = Instance.new("ScreenGui")
            gui.Parent = world
            local video = Instance.new("VideoFrame", gui)
            _G.video = video
            _G.heard = {{}}
            for _, name in {{ "Loaded", "LoadFailed", "Played", "Paused", "Stopped", "Ended", "DidLoop" }} do
                video[name]:Connect(function(...)
                    table.insert(_G.heard, name)
                end)
            end
            assert(video.Status == Enum.AssetStatus.None)
            assert(video.Duration == 0 and not video.Playing)
            assert(video.Volume == 1 and video.PlaybackSpeed == 1)
            video.Asset = "{clip}"
            "#,
            clip = clip("av1-opus.webm")
        ),
        "setup",
    );
    step_until(&host, "_G.video.Status == Enum.AssetStatus.Loaded");
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(table.find(_G.heard, "Loaded"), "Loaded fired")
        assert(math.abs(video.Duration - 1) < 0.05, video.Duration)
        assert(video.Resolution == Vector2.new(64, 48), tostring(video.Resolution))
        assert(math.abs(video.FrameRate - 24) < 0.5, video.FrameRate)
        assert(video.LoadError == "")
        assert(not pcall(function() video.Duration = 3 end), "Duration is read-only")
        assert(not pcall(function() video.Resolution = Vector2.one end), "Resolution is read-only")
        assert(not pcall(function() video.Status = Enum.AssetStatus.Failed end))
        video:Play()
        assert(video.Playing and video.PlaybackPosition == 0)
        "#,
        "play",
    );
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(math.abs(video.PlaybackPosition - 0.5) < 0.02, video.PlaybackPosition)
        video:Pause()
        assert(not video.Playing)
        "#,
        "pause",
    );
    host.step(0.5);
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(math.abs(video.PlaybackPosition - 0.5) < 0.02, "paused holds the playhead")
        video.PlaybackSpeed = 2
        video:Resume()
        "#,
        "resume",
    );
    host.step(0.3);
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(not video.Playing, "ran to its end at double speed")
        assert(math.abs(video.PlaybackPosition - video.Duration) < 1e-6)
        assert(table.find(_G.heard, "Ended"))
        video.PlaybackSpeed = 1
        video.Looped = true
        video:Resume()
        -- Resume at the end starts over.
        assert(video.PlaybackPosition == 0)
        "#,
        "loop",
    );
    host.step(0.75);
    host.step(0.5);
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(video.Playing and table.find(_G.heard, "DidLoop"))
        assert(math.abs(video.PlaybackPosition - 0.25) < 0.06, video.PlaybackPosition)
        video.PlaybackPosition = 0.8
        assert(math.abs(video.PlaybackPosition - 0.8) < 1e-6, "a seek")
        video.PlaybackPosition = 99
        assert(math.abs(video.PlaybackPosition - video.Duration) < 1e-6, "seeks stop at the end")
        video:Stop()
        assert(not video.Playing and video.PlaybackPosition == 0)
        local heard = table.concat(_G.heard, " ")
        assert(heard:find("Played") and heard:find("Paused") and heard:find("Stopped"), heard)
        "#,
        "seek",
    );
}

#[test]
fn video_load_reports_missing_or_invalid_content() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local video = Instance.new("VideoFrame")
        _G.video = video
        _G.reason = nil
        video.LoadFailed:Connect(function(reason)
            _G.reason = reason
        end)
        video.Asset = "file:///no/such/video.mp4"
        "#,
        "missing",
    );
    step_until(&host, "_G.reason ~= nil");
    run_checked(
        &host,
        r#"
        local video = _G.video
        assert(video.Status == Enum.AssetStatus.Failed)
        assert(video.LoadError == _G.reason and #_G.reason > 0, _G.reason)
        video:Play()
        assert(video.Playing)
        "#,
        "failed",
    );
    host.step(1.0);
    run_checked(
        &host,
        r#"
        assert(_G.video.PlaybackPosition == 0, "a video that did not load does not run")
        _G.video.Asset = "example://123"
        "#,
        "unsupported",
    );
    step_until(&host, "_G.video.Status == Enum.AssetStatus.Failed");
}

#[test]
fn shared_video_surfaces_release_audio_and_image() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local video = Instance.new("VideoFrame")
        local group = Instance.new("SoundGroup", game:GetService("Audio"))
        video.SoundGroup = group
        assert(video.SoundGroup == group)
        assert(not pcall(function() video.SoundGroup = video end), "only a SoundGroup")
        video.Volume = 20
        assert(video.Volume == 10, "volumes stop at 10")
        video.RolloffMinDistance = 8.4
        assert(video.RolloffMaxDistance == 28)
        video.RolloffMaxDistance = 1.4
        assert(math.abs(video.RolloffMaxDistance - 8.4) < 1e-5, "max is never under min")
        video.RollOffMode = Enum.RollOffMode.Linear
        assert(video.RollOffMode == Enum.RollOffMode.Linear)
        assert(not pcall(function() video.PlaybackPosition = 0 / 0 end), "NaN is refused")

        assert(video.ScaleType == Enum.ScaleType.Stretch)
        video.ScaleType = Enum.ScaleType.Fit
        assert(video.ScaleType == Enum.ScaleType.Fit)
        video.ScaleType = Enum.ScaleType.Tile
        assert(video.ScaleType == Enum.ScaleType.Stretch, "videos do not tile")
        video.ResampleMode = Enum.ResamplerMode.Pixelated
        assert(video.ResampleMode == Enum.ResamplerMode.Pixelated)
        video.VideoColor = Color.new(1, 0, 0)
        video.VideoTransparency = 2
        assert(video.VideoColor == Color.new(1, 0, 0) and video.VideoTransparency == 1)

        assert(not pcall(function() return video.Image end))
        assert(not pcall(function() return video.PlayOnRemove end))
        local label = Instance.new("ImageLabel")
        -- What is Sound's or an image's stays theirs.
        assert(not pcall(function() return label.Autoplay end))
        assert(not pcall(function() return label.VideoColor end))
        local frame = Instance.new("Frame")
        assert(not pcall(function() frame:Play() end))
        assert(not pcall(function() return frame.Loaded end))
        local sound = Instance.new("Sound")
        sound.Volume = 0.25
        assert(sound.Volume == 0.25)
        assert(not pcall(function() return sound.Status end))
        local scene = Instance.new("SceneFrame")
        scene.Resolution = 2
        assert(scene.Resolution == 2, "a SceneFrame's Resolution is still its scale")
        "#,
        "surface",
    );
}

#[test]
fn video_autoplay_runs_once_per_visible_copy() {
    let (_world, host) = host();
    run_checked(
        &host,
        &format!(
            r#"
            local template = Instance.new("VideoFrame")
            template.Asset = "{clip}"
            template.Autoplay = true
            template.Parent = game:GetService("Shared")
            _G.template = template
            "#,
            clip = clip("h264-aac.mp4")
        ),
        "template",
    );
    step_until(&host, "_G.template.Status == Enum.AssetStatus.Loaded");
    run_checked(
        &host,
        r#"
        assert(not _G.template.Playing, "a template in storage waits")
        local screen = Object.block({ Parent = world })
        local surface = Instance.new("SurfaceGui", screen)
        _G.copy = _G.template:Clone()
        -- A screen on a part: shown in the world.
        _G.copy.Parent = surface
        "#,
        "copy",
    );
    step_until(&host, "_G.copy.Playing");
    run_checked(
        &host,
        r#"
        local copy = _G.copy
        copy:Pause()
        copy.Autoplay = false
        copy.Autoplay = true
        "#,
        "toggle",
    );
    host.step(0.1);
    run_checked(
        &host,
        r#"assert(not _G.copy.Playing, "Autoplay acts once, not as a switch")"#,
        "once",
    );
}

#[test]
fn video_save_preserves_source_and_cue() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local video = Instance.new("VideoFrame", world)
        video.Name = "Screen"
        video.Asset = "asset://videos/intro.mp4"
        video.Autoplay = true
        video.Looped = true
        video.Volume = 0.5
        video.PlaybackSpeed = 1.5
        video.PlaybackPosition = 12.25
        video.ScaleType = Enum.ScaleType.Crop
        video.VideoColor = Color.new(0.5, 0.5, 1)
        "#,
        "author",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let video = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::GuiObject(gui) => gui.video.clone(),
            _ => None,
        })
        .expect("the VideoFrame loads");
    assert_eq!(video.asset, "asset://videos/intro.mp4");
    assert!(video.autoplay && video.looped && !video.playing);
    assert_eq!((video.volume, video.speed), (0.5, 1.5));
    assert!((video.position - 12.25).abs() < 1e-9 && video.cue == video.position);
    assert_eq!(video.scale_type, 4);
    assert_eq!(video.color, [0.5, 0.5, 1.0]);
    assert_eq!(video.status, 0, "what loading found is not saved");
}
