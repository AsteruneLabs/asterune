# Audio test place

The sound range lets you test built-in client audio cues individually.

Run it with the sandbox example, from `engine`:

```sh
ASTERUNE_ENGINE_SCRIPT=dev/places/audio/00-sound-range.astra \
  cargo run --release -p asterune-engine --features examples --example sandbox
```

`game.Name` is the `ClockTime`, as in the other dev places. Deterministic
captures work the same way too (`ASTERUNE_CAPTURE_PATH`, `ASTERUNE_CAPTURE_VIEW`,
…); see [`../lighting/README.md`](../lighting/README.md) for the full list.

## Stations

Each station isolates a set of cues.

| Station | Direction | Behavior |
| --- | --- | --- |
| Material walk | Straight ahead (+Z) | Walk across eight labeled strips to hear each footstep set in order. Two strips check family mappings. Cobblestone uses Stone and Sand uses Grass. |
| Drop tower | Right (+X) | Side stairs reach ledges at 3, 16, 34, and 70 studs. Falls under 4 studs trigger a footfall. Falls over 26 trigger a heavy landing. At 70 studs the wind reaches full volume before landing. |
| Pool | Left (−X), forward | Jump from the deck for the entry splash. The pool is 23 studs deep, so the character swims and triggers the swim loop. |
| Death shaft | Left (−X), behind | In this bottomless shaft, `FallenDestroyHeight` is −180. Wind should continue after death in midair until the body stops. |

## HUD

- **Status** shows `Character.FloorMaterial`, character state, health, both volume controls, and the footfall count.
- **Heard** lists the last seven sounds that started, with the instance, asset, and playback volume. Check the actual volume to distinguish a quiet cue from one that never played.
- **Audition** lets you select any sound with `Q` or `E` and play it with `F`. A separate `Sound` on the head uses the same spatial audio path, so you can preview death or recovery without triggering the action.

## Controls

| Key | Behavior |
| --- | --- |
| `Q` / `E` | move through the library |
| `F` | play the selected sound |
| `[` / `]` | character sound master volume, ±0.05 |
| `-` / `=` | footstep volume, ±0.02 |
| `R` | put both back to their defaults |

The volume controls update attributes on the character’s `CharacterSounds` folder. Copy the values shown on the HUD into `assets/scripts/character/CharacterSounds.astra` or your own place. See [Audio](../../../../docs/guides/audio.md) for the override settings.
