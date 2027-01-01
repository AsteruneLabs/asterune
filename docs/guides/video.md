# Video

A `VideoFrame` plays video in any GUI container: on screen in a `ScreenGui`, on a 3D Object surface via a `SurfaceGui` (such as a TV, cinema screen, or billboard), or facing the camera via a `BillboardGui`. Audio from a `SurfaceGui` or `BillboardGui` plays positionally from the host Object with the same distance rolloff options as `Sound`, and can be routed through a `SoundGroup`.

```text
VideoFrame             GuiObject: Size, Position, CornerRadius, components (Corner, Stroke, …)
  .Asset               Video asset URI (e.g., asset://videos/intro.mp4)
  :Play() :Pause()     Start from beginning, hold current frame,
  :Resume() :Stop()    continue from current frame, reset to start and stop
  .PlaybackPosition    Playhead in seconds; write to seek
  .Playing  .Duration  Read-only playback state and length
  .Looped .Autoplay .Volume .PlaybackSpeed
  .Status              Enum.AssetStatus: None, Loading, Loaded, Failed
  .Loaded .LoadFailed  Signals (.LoadError holds the failure reason)
```

## Quick start

1. In Studio, press `Ctrl+I` (**Import**) and select a `.mp4` or `.webm` file. Studio validates the file with the same decoder used at runtime and rejects unsupported files with an error explaining why. Imported videos are placed in `assets/videos/` with a thumbnail preview.
2. Select an Object and choose **Add as Video** on the asset to attach a front-facing `SurfaceGui` containing a full-size `VideoFrame` with `Autoplay` enabled, or select any `ScreenGui` or GUI element to insert the `VideoFrame` inside it.
3. Press **Play**. In the editor viewport, a `VideoFrame` displays the still frame at `PlaybackPosition`; in a running game, it plays continuously.

Creating and controlling a `VideoFrame` from a script:

```luau
--!strict
local screen = world.Cinema.Screen.SurfaceGui
local video = Instance.new("VideoFrame")
video.Size = UDim2.fromScale(1, 1)
video.ScaleType = Enum.ScaleType.Fit -- letterboxed; Crop fills, Stretch distorts
video.Asset = "asset://videos/trailer.mp4"
video.Looped = true
video.Parent = screen

video.Loaded:Connect(function()
	print(`{video.Duration} s at {video.Resolution.X}×{video.Resolution.Y}`)
	video:Play()
end)
video.LoadFailed:Connect(function(reason)
	warn("Failed to load video:", reason)
end)
video.Ended:Connect(function()
	print("done")
end)
```

## Supported formats

| Container | Video codecs | Audio codecs |
| --- | --- | --- |
| MP4, M4V, MOV | H.264, AV1 | AAC, MP3, Opus, FLAC, PCM |
| WebM, MKV (Matroska) | AV1, H.264 | Opus, Vorbis, AAC, MP3, FLAC, PCM |

- AV1: 8-bit, 10-bit, and 12-bit; 4:2:0, 4:2:2, and 4:4:4 chroma subsampling.
- H.264: 8-bit 4:2:0 (Constrained Baseline, Main, and High profiles).
- Color: BT.601, BT.709, and BT.2020 color spaces in both limited and full range.
- Audio: Surround Opus, Vorbis, and FLAC tracks are downmixed to stereo. AAC supports mono and stereo only (5.1 AAC tracks play muted and display an import warning).
- Containers: Fragmented MP4 and Matroska files with unknown cluster sizes (such as live recordings) are supported.

VP8, VP9, HEVC, and H.264 profiles beyond 8-bit 4:2:0 (High 10, 4:2:2, 4:4:4) are not supported; Studio rejects them on import and sets `LoadError` at runtime. Re-encode unsupported files with `ffmpeg`:

```sh
# AV1 + Opus: royalty-free, compact, recommended for new assets
ffmpeg -i in.mov -c:v libsvtav1 -crf 32 -preset 6 -g 120 -c:a libopus out.webm
# H.264 + AAC: fast decode, wide compatibility
ffmpeg -i in.mov -c:v libx264 -crf 20 -preset slow -g 120 -c:a aac out.mp4
```

Set a keyframe interval of a few seconds (`-g`) so seeking stays responsive, since seeking decodes forward from the preceding keyframe.

## Playback behavior

- **Game clock synchronization**: `PlaybackPosition` advances with game time scaled by `PlaybackSpeed`, matching `Sound`. Scripts reading `PlaybackPosition` observe the currently displayed timestamp, and `Ended` / `DidLoop` fire on that clock. Servers advance the clock by reading only the container index without decoding frames. On clients, each active video decodes a few frames ahead on its own thread; seeks decode from the nearest preceding keyframe, and looped videos decode continuously across the loop boundary.
- **Display-sized frame conversion**: Frames color-convert and scale at their on-screen pixel dimensions (for example, a 4K video in a 300 px frame converts near 300 px). Late frames are dropped before conversion.
- **Audio synchronization**: Audio streams into the mixer at `PlaybackSpeed` (changing playback rate shifts pitch, matching `Sound`). If audio drifts more than roughly `0.1 s` from the video playhead after a hitch or seek, audio re-syncs to the playhead. Pausing the game pauses video audio.
- **Autoplay**: A `VideoFrame` with `Autoplay = true` starts playing from its current `PlaybackPosition` the first time it enters an active GUI tree (`World`, `UI`, or `EngineUI`) in a running game. Templates stored in `Shared` stay idle, and each cloned copy starts automatically when placed in an active tree. Enabling `Autoplay` after the frame is already mounted does not start playback; call `Play()`.
- **Replication**: `VideoFrame` properties replicate like standard instance properties. The playhead replicates only on explicit cue actions (`Play`, `Pause`, `Resume`, `Stop`, or setting `PlaybackPosition`), after which each client advances its own clock. `Pause` cues the exact pause timestamp so all clients hold on the same frame.
- **3D world rendering**: A `SurfaceGui` containing a `VideoFrame` respects `LightInfluence` and `Brightness` and flags its pixels as dynamic to temporal anti-aliasing so moving video does not smear.

## Members

| Member | Description |
| --- | --- |
| `Asset: Content` | Video asset URI (`asset://…` or `file://` path). |
| `Playing: boolean` | Read-only. Controlled via `Play`, `Pause`, `Resume`, and `Stop`. |
| `Autoplay: boolean` | Automatically starts playback when first mounted in a running game. |
| `Looped: boolean` | Restarts at the end (firing `DidLoop`) instead of stopping. |
| `PlaybackPosition: number` | Playhead time in seconds. Writing seeks to the given time (clamped to `Duration`). |
| `PlaybackSpeed: number` | Playback rate (`0` to `8`; `1` is normal speed). |
| `Volume: number` | Audio volume (`0` to `10`). |
| `Duration: number` | Read-only length in seconds (`0` until loaded). |
| `Resolution: Vector2` | Read-only encoded frame size in pixels. |
| `FrameRate: number` | Read-only encoded frames per second. |
| `Status: Enum.AssetStatus` | Read-only load state: `None`, `Loading`, `Loaded`, or `Failed`. |
| `LoadError: string` | Read-only error message when `Status` is `Failed`. |
| `ScaleType: Enum.ScaleType` | Aspect-ratio scaling: `Stretch`, `Fit` (letterboxed), or `Crop`. |
| `ResampleMode: Enum.ResamplerMode` | Filtering mode; `Pixelated` preserves sharp texels when upscaled. |
| `VideoColor: Color`, `VideoTransparency: number` | Color tint and opacity multiplier applied to video frames. |
| `SoundGroup: SoundGroup?` | Optional mix bus for video audio. |
| `RolloffMinDistance`, `RolloffMaxDistance`, `RollOffMode` | Distance attenuation parameters for world-space playback. |
| `Play()` | Starts playback from `0`. Fires `Played`. |
| `Pause()` | Holds on the current frame. Fires `Paused`. |
| `Resume()` | Continues from `PlaybackPosition` (or from `0` if already ended). Fires `Played`. |
| `Stop()` | Stops playback and resets `PlaybackPosition` to `0`. Fires `Stopped`. |
| `Loaded()`, `LoadFailed(reason)` | Fires once per asset load attempt. |
| `Ended()`, `DidLoop()` | Fires at end of stream when unlooped or looped respectively. |

Property names follow `Sound` conventions: `Asset`, `PlaybackPosition`, `Duration`, and `Status`.

## Codec licensing

Standard builds include all supported codecs:

- **AV1**: `rav1d` (BSD-2-Clause), decoding 1080p at roughly 3× real time on a desktop CPU.
- **H.264**: Cisco OpenH264 (BSD-2-Clause). Because H.264 is patent-encumbered and only Cisco's prebuilt binaries carry Cisco's patent license, verify regional patent requirements before distributing a custom source-built binary with H.264 enabled.
- **Opus**: Reference `libopus` (BSD-3-Clause).
- **AAC, Vorbis, MP3, and FLAC**: Provided by Symphonia.

To omit video support completely in a custom Rust or minimal build, remove the `video` module from `runtime.modules` in `asterune.json`.
