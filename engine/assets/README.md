# Client assets

The client binary embeds the resources in this directory. [Exporting](../../docs/guides/export.md) packages project images, audio, and materials alongside the game file. Design exports, demo places, and import tools remain in [`../dev`](../dev/README.md) and are never embedded.

| Directory | Description |
| --- | --- |
| `branding/` | Windows resource icon, rounded app icon (PNG and predecoded RGBA for windows and taskbars), and bare PNG logo for `asterune://logo`. |
| `icons/` | One SVG per icon, rasterized into the glyph atlas at the requested size. Use `asterune://icon/<name>`. `dev/tools/class-icons/build.py` generates Studio class icons in `icons/class/` from [Phosphor](https://phosphoricons.com) duotone icons and matching composites. `dev/tools/class-icons/interface.py` generates interface icons from the same set. The MIT license is bundled. `icons/brand/` holds logos from [Simple Icons](https://simpleicons.org) (CC0). Window buttons and view-cube faces are hand drawn. |
| `emoji/` | `dev/tools/emoji/build.py` generates `twemoji.png` (`asterune://emoji`) and its index, `studio/ui/EmojiData.astra`. Studio chat and reactions use several hundred 72 px [Twemoji](https://github.com/jdecked/twemoji) images on one sheet. CC-BY 4.0 license and attribution are included. |
| `vr/` | The hands a VR player sees: the WebXR generic hands (MIT, license beside them), skinned to OpenXR's 26 hand joints. |
| `animations/` | The default character's `KeyframeSequence` containers, registered as `clip://character/<name>`. |
| `scripts/core/` | The in-game interface's controllers and views. See [the in-game interface](../../docs/guides/core-ui.md). |
| `scripts/game-ui/` | GameUI, the components the in-game interface is drawn with. |
| `scripts/ui/` | AsteruneUI, the components Studio and the developer tools are drawn with. |
| `scripts/character/` | `Animate.astra`, the character-owned R6 controller, and `CharacterSounds.astra`, the locomotion sound controller beside it. |
| `scripts/player/` | The local-player policy modules the engine installs into `Client`. |
| `scripts/places/` | `default.astra`, the place a client runs when it is given no other. |
| `textures/` | Effect textures: decals, display lookup tables, light cookies and IES profiles, and the particle sprite sheets. The built-in surface materials are packs in [`../content/materials`](../content/materials/ATTRIBUTION.md), not textures here. |
| `sounds/` | The sounds the client carries rather than fetches: character cues, footfall sets, and the water splash. A place names one as `asterune://sound/<name>`. See [`sounds/README.md`](sounds/README.md). |

The fire, smoke, explosion, sparkles and glow sprites in `textures/particles/` are made from
[Kenney](https://kenney.nl)'s Particle Pack and Smoke Particles (CC0) by
`dev/tools/particle-sprites.py`. `dev/tools/water/sprites.py` draws the water sprites and
`dev/tools/generate-bundled-decals.py` the decals. To replace one, put a new file at the same path.

## Adding an asset

Declare it in `crates/project-assets/src/assets.rs`, the central resource registry.
Keep the `include_bytes!`/`include_str!` calls together so the shipped resource
boundary can be inspected without searching the whole crate.

Register Astra modules installed in the `DataModel` separately. For each file in `scripts/core/`, `scripts/character/`, and `scripts/player/`, specify its class, name, and parent.
Character/player tables live in `app/client_scripts.rs`; shared core defaults
and overlay contracts live in `asterune-core-scripts`. `shell_assets.rs` owns
shell modules. A development build started with
`ASTERUNE_LIVE_SCRIPTS=1` reads those files from this checkout instead of the
copies it embedded, so a script is edited without a rebuild.
