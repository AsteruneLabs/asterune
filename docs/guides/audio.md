# Audio

Asterune plays 2D and spatial 3D audio through `Sound` instances, organizes mixing buses and sidechain ducking with `SoundGroup`, applies real-time DSP with `SoundEffect` instances, and supports sample-accurate scheduling and procedural PCM streams.

## Playing sounds

A `Sound` parented to an `Object` plays positionally from that `Object`'s world position with stereo panning, distance attenuation, and Doppler shift. Parented anywhere else (such as `Audio` or a `Folder`), it plays non-positionally.

```luau
local sound = Instance.new("Sound")
sound.Asset = "asterune://sound/impact/water"
sound.Volume = 0.4
sound.Parent = world.Bell
sound:Play()
```

Reference project audio files under `assets/Audio/` with `asset://Audio/...`. Built-in engine sounds use `asterune://sound/...` (for example, impacts, footsteps, and UI cues) and ship embedded in the engine. Supported audio formats include WAV, OGG/Vorbis, MP3, and FLAC (plus AAC/MP4 for streamed playback).

Assets smaller than 512 KiB decode into memory for instant playback; assets 512 KiB or larger stream from disk automatically. Attaching per-voice `SoundEffect` instances other than `PitchShiftSoundEffect` decodes the asset into memory on playback.

### `Sound` properties, methods, and events

| Member | Default | Description |
| --- | --- | --- |
| `Asset` | `""` | Content ID (`asset://Audio/...` or `asterune://sound/...`). |
| `Volume` | `0.5` | Linear gain (`0` to `10`). |
| `PlaybackSpeed` | `1.0` | Playback speed and pitch multiplier. |
| `Looped` | `false` | Repeats continuously when `true`. |
| `PlaybackPosition` | `0.0` | Current playback cursor in seconds. |
| `Duration` | read-only | Total length in seconds. |
| `Playing` | read-only | `true` while playing. |
| `RolloffMinDistance` | `3.0` | Distance in meters within which a 3D sound plays at full volume. |
| `RolloffMaxDistance` | `28.0` | Distance in meters beyond which a 3D sound is silent. |
| `RollOffMode` | `Inverse` | Distance attenuation curve (`Inverse`, `Linear`, or `LinearSquare`). |
| `SoundGroup` | `nil` | Target `SoundGroup` mix bus. |
| `PlayOnRemove` | `false` | Plays once when the `Sound` is removed from the scene. |

Control playback with `Play()`, `Pause()`, `Resume()`, `Stop()`, and `PlayAt(audioTime)` (schedules sample-accurate start against `Audio:GetAudioTime()`, up to 3,600 seconds ahead). Listen to `Played`, `Paused`, `Stopped`, `Ended`, and `DidLoop(soundId, loopCount)`.

## `Audio` service and world settings

`game:GetService("Audio")` controls global output and the 3D listener:

- `Audio.MasterVolume`: Master gain (`0` to `1`, default `1.0`).
- `Audio.Listener`: Optional `Object` whose position acts as the 3D listener (defaults to the active `Camera`, using the camera's right vector for stereo panning).
- `Audio.RespectFilteringEnabled`: Controls whether client-side sound playback stays local (`true` by default).
- `Audio:GetAudioTime()`: Returns the audio engine clock in seconds for sample-accurate scheduling with `Sound:PlayAt`.

Configure spatial acoustics in **Project Settings → Audio** (`Settings.Audio`):

- `DopplerScale` (`1.0`, range `0` to `10`, clamped `0.5×` to `2.0×` shift against 343 m/s speed of sound)
- `DistanceFactor` (`1.0`, range `0.01` to `100`)
- `RolloffScale` (`1.0`, range `0` to `10`)
- `AmbientReverb` (`Enum.ReverbType`, default `NoReverb`; overridden locally by spatial `Volume.Reverb`)

## Mixing with `SoundGroup`

Create `SoundGroup` instances under `Audio` to build a hierarchical mix graph (nested `SoundGroup` instances route into their parent group):

- **Volume**: `SoundGroup.Volume` (`0` to `10`, default `1.0`) updates live without interrupting playing sounds.
- **Aux sends**: Set `SendTo` to another `SoundGroup` and adjust `SendLevel` (`0` to `1`, default `0.5`) to feed a shared send/return bus (for example, shared echo or distortion).
- **Sidechain ducking**: Set `DuckedBy` to a source `SoundGroup` so loud signals on that bus attenuate this group automatically (`DuckAmount` `0` to `1`, `DuckAttack` default `0.05` s, `DuckRelease` default `0.4` s).

Changing bus routing (`SendTo`, `DuckedBy`) or adding/removing effects on a bus rebuilds that bus and stops voices currently routed through it.

## Sound effects (`SoundEffect`)

Parent `SoundEffect` instances under a `Sound` (per-voice) or a `SoundGroup` (bus-wide). All effects share `Enabled` (`true`) and `Priority` (`0`; lower values process earlier in the chain):

| Effect | Parameters (defaults) |
| --- | --- |
| `ChorusSoundEffect` | `Depth` (`0.5`), `Rate` (`0.5` Hz), `Mix` (`0.5`) |
| `FlangeSoundEffect` | `Depth` (`1.0`), `Rate` (`1.0` Hz), `Mix` (`0.5`) |
| `EchoSoundEffect` | `Delay` (`1.0` s), `Decay` (`0.5`), `Feedback` (`0.5`), `DryLevel` (`0` dB), `WetLevel` (`0` dB) |
| `EqualizerSoundEffect` | `LowGain`, `MidGain`, `HighGain` (`0` dB); `LowFrequency` (`400` Hz), `MidFrequency` (`1000` Hz), `HighFrequency` (`4000` Hz) |
| `PitchShiftSoundEffect` | `Octave` (`1.0`, range `0.01` to `4.0`; works on streamed sounds) |
| `TremoloSoundEffect` | `Depth` (`0.5`), `Duty` (`0.5`), `Frequency` (`5.0` Hz) |
| `DistortionSoundEffect` | `Drive` (`0.5`), `Tone` (`0.5`), `Mix` (`0.5`) |
| `CompressorSoundEffect` | `Threshold` (`-20` dB), `Ratio` (`2.0`), `Attack` (`0.1` s), `Release` (`0.1` s), `GainMakeup` (`0` dB) |

Send/return buses process `EchoSoundEffect`, `DistortionSoundEffect`, and `CompressorSoundEffect` live on the bus.

## Procedural audio and live streams

Generate audio from Astra scripts without pre-recorded files using `Sound:SetPcm` or `Sound:CreateStream`:

```luau
-- Play a generated 440 Hz sine burst (mono, 48 kHz)
local sampleRate = 48000
local count = sampleRate // 2
local pcm = buffer.create(count * 4)
for i = 0, count - 1 do
	buffer.writef32(pcm, i * 4, math.sin(2 * math.pi * 440 * i / sampleRate) * 0.25)
end

local synth = Instance.new("Sound", game.Audio)
synth:SetPcm(pcm, sampleRate, 1)
synth:Play()
```

- **`Sound:SetPcm(samples, sampleRate?, channels?)`**: Accepts a `buffer` of little-endian `f32` samples (clamped to `-1..1`) or a table of numbers. Defaults to `48000` Hz (`8000` to `192000`) and `1` channel (`1` or `2`, interleaved), up to 10 minutes of stereo audio at 48 kHz. Pass `nil` to revert to `Asset`.
- **`Sound:CreateStream(sampleRate?, channels?) -> AudioStream`**: Opens a live 10-second ring buffer for synthesized audio or voice chat. Push chunks with `stream:Push(samples)` (returns queued seconds), clear with `stream:Clear()`, and monitor `SampleRate`, `Channels`, `QueuedSeconds`, `PlayedSeconds`, and `StarvedSeconds`.

## Character sounds

The `@asterune/character` package's `character/CharacterSounds` core script drives locomotion audio for the local character alongside `character/Animate` (see [Characters](characters.md) and [Core UI](core-ui.md)). It attaches sound cues under the character's head, triggers footsteps based on animation markers or distance traveled across `FloorMaterial`, and scales landing impacts by fall height.

Customize default character audio without ejecting the script:

- Adjust the generated cue `Sound` instances (`Jump`, `Land`, `LandHeavy`, `GetUp`, `Died`, `FreeFall`, and `Swim`) under the character's head.
- Set attributes on a `CharacterSounds` folder inside the character to tune behavior live: `Enabled`, `Footsteps`, `Volume`, `WalkStride`, `ClimbStride`, `PitchJitter`, and `FootstepVolume`.
- Add a `Footsteps` folder beneath `CharacterSounds` containing child folders of `Sound` instances named after a material or surface family (such as `Cobblestone` or `Grass`).
- Add a `SoundGroup` named `CharacterSounds` under `Audio` to route all generated character cues through a shared mix bus.

The pooled `Footstep1`–`Footstep3` voices swap assets on each step, so control footstep loudness via the `FootstepVolume` attribute. To replace the controller entirely, eject `Client/CharacterSounds` from `@asterune/character` or place a custom `CharacterSounds` script inside the character.
