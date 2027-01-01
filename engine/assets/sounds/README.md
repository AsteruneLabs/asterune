# Client sounds

The sounds the client carries rather than fetches. Each is registered under its
path without the extension:

```text
asterune://sound/<directory>/<name>
```

so `sounds/footstep/grass-1.ogg` is `asterune://sound/footstep/grass-1`. They
are embedded rather than read from this directory, because a shipped client has
no `assets/` folder beside it. The list is in
`crates/project-assets/src/assets.rs`, so a new file here is not playable until
it is named there.

| Directory | What it holds |
| --- | --- |
| `character/` | The cues a body makes: `jump`, `land`, `land-heavy`, and the `fall-wind` and `swim-stroke` loops. |
| `footstep/` | Footfall sets, `<surface>-1..4`. `default` covers plastic — the material a part has unless told otherwise — and is the fallback for anything unmapped; `stone`, `wood`, `metal`, `grass`, `gravel`, `sand`, `snow`, `ice` and `carpet` are chosen by `Character.FloorMaterial`. |
| `water/` | The `fall`, `river` and `shore` loops the engine plays where water runs, falls and breaks. `dev/tools/water/sounds.py` makes them. |
| `impact/` | Impacts the engine plays itself. `water` is the splash, for a character entering water and for any part that hits it. |

Every name is spelled out in full in both `assets.rs` and
`scripts/character/CharacterSounds.astra`, and an engine test checks the two
against each other and against this directory — so a file added here without
being named is a test failure rather than a sound nobody ever hears.

## The format, and why

Every file is **Ogg Vorbis, mono, 44.1 kHz, loudness-matched under a -3 dBFS
peak ceiling**, with silence trimmed off both ends.

* **Vorbis, not MP3.** MP3 pads the head and tail of every file with encoder
  delay — about 45 ms on the sources these came from. On a 0.3-second footstep
  that padding is audible latency between the foot landing and the sound; on a
  loop it is an audible gap. Vorbis has neither.
* **Mono.** The spatialiser pans a mono source. A stereo source arrives with an
  image of its own and fights the pan.
* **One sample rate.** Nothing in the library then resamples differently from
  anything else.
* **Levelled by loudness, not by peak.** Matching peaks is what a naive
  normalise does, and it is wrong here: these sources ran an 18 dB spread in RMS
  at identical peaks, so the dense ones — a death cry, a landing thud — came out
  shouting beside the sparse ones. Each file is levelled so its loudest part
  sits at the same RMS instead, and then held under the ceiling. Relative
  loudness lives in the volume tables of whatever plays a sound, not baked into
  the file, so a place that drops in its own recording gets the level the module
  asked for rather than the level the file happened to have.
* **A -3 dBFS ceiling, not 0.** That headroom is not caution: Vorbis decodes up
  to about 1 dB hotter than the PCM it encoded, and the ceiling is what absorbs
  the overshoot.

## Replacing one

Drop a new file at the same path; nothing else moves and no code changes.
A replacement is finished when it preserves the behaviour the client was tuned
against: the trimmed head (a footstep that starts 40 ms in reads as lag), the
peak level, and for `character/fall-wind` and `character/swim-stroke` a body
that loops without a seam.

## Sources

Every file but the `water/` loops is cut, trimmed, levelled and re-encoded from a recording released
under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/) (no
attribution required; credited here anyway).

| Files | Source |
| --- | --- |
| `footstep/default-*` | [Footsteps on tile](https://freesound.org/s/764530/) by ChloePieterse |
| `footstep/stone-*` | [Footsteps - Stone, Rock, Concrete, Cement](https://freesound.org/s/813622/) by SecureSubset |
| `footstep/wood-*` | [Footsteps_Wood_Walk_Mono.wav](https://freesound.org/s/543685/) by Nox_Sound |
| `footstep/metal-*` | [Walking on metal](https://freesound.org/s/696374/) by Sanderboah |
| `footstep/grass-*` | [Hiking Boot Footsteps on Grass](https://freesound.org/s/521587/) by Fission9 |
| `footstep/gravel-*` | [Footsteps_Boots_Gritty_Ground_(Gravel).wav](https://freesound.org/s/530589/) by Nox_Sound |
| `footstep/sand-*` | [Footsteps_Mountain_Boots_Wet_Sand_Sequence_Mono.wav](https://freesound.org/s/564893/) by Nox_Sound |
| `footstep/snow-*` | [SFX-FootstepsOnSnow](https://freesound.org/s/788032/) by soundandmelodies |
| `footstep/ice-*` | [footsteps crunchy ice.wav](https://freesound.org/s/263491/) by lwdickens |
| `footstep/carpet-*` | [FootstepsCarpet.wav](https://freesound.org/s/509534/) by MindlessTrails |
| `character/jump` | `cloth2` from [RPG Audio](https://kenney.nl/assets/rpg-audio) by Kenney |
| `character/land`, `character/land-heavy` | `impactSoft_*` and `footstep_concrete_*` from [Impact Sounds](https://kenney.nl/assets/impact-sounds) by Kenney, layered |
| `character/fall-wind` | [air_rush.wav](https://freesound.org/s/267899/) by ChemiCatz |
| `character/swim-stroke` | [POOL SWIMMING R-L](https://freesound.org/s/530158/) by tbsounddesigns |
| `impact/water` | [Big Water Splash](https://freesound.org/s/442773/) by qubodup |
| `water/*` | Synthesised by `dev/tools/water/sounds.py`; no recording is in them |
