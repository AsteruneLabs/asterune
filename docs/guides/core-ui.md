# Core UI

The default in-game interface includes a top bar, chat, player list, nameplates, notices, proximity prompts, join screen, and **Escape** menu. You can inspect, copy, or replace these elements when adding scores, team information, or branding.

Astra games run Astra modules. Rust games run native core scripts with the same layout and behavior.

Both versions use `GameUI`. Astra games load it with `require("@asterune/game-ui")`. Studio uses `@asterune/ui`, so changes to Studio styles do not affect games.

## GameUI conventions

- **Surfaces**: Chrome uses GameUI glass. Persistent HUD elements use translucent `hud` glass with no shadow so the world remains visible; menus, dialogs, and open dropdown lists are nearly opaque.
- **Selection states**: `looks.lit` (accent) highlights the active menu tab or selected option. Over live gameplay, `looks.held` indicates an open top-bar button and highlights the local player's row without drawing excessive attention. `looks.primary` marks the primary action and active toggles.
- **Settings controls**: Controls match value types: switches for booleans, sliders with inline numeric readouts, `segments` for up to three choices, and `dropdown` + `options` for more. All controls share `control.width` and align to the same right edge.
- **Detail column**: Setting rows show concise labels while a right-hand details column explains the hovered or focused row or choice and lists its default value. On narrow viewports (`menu.narrow`), descriptions move inline under the label. Controls notify their parent row via `watch`. The players tab omits the detail column and spans the full width.
- **Nested radii**: Inner corner radii shrink relative to their outer container by the padding between them (`radius` tokens).
- **Identity tiles**: Players and notices render as tinted square tiles behind a matching-color initial or icon.
- **Menu isolation**: Opening the **Escape** menu hides the top bar, chat, player list, prompts, and active notices. Incoming notices wait until the menu closes.

Both menus share the same settings categories, labels, and descriptions.

## In Studio

Studio materializes Astra core UI modules under `EngineUI` in every scene document so you can inspect and edit them with standard tools:

```text
EngineUI/
  CoreScripts/
    GameUI/...
    ...controllers and modules...
  AstGui/
    StarterScript
```

Package-provided scripts (character controls, animation, character sounds, HUD, VR) appear under the Explorer's **Packages** root (see [Packages](packages.md#in-studio)).

The engine embeds the default scripts and assigns stable IDs to them.

## Customizing default scripts

Open any script under `EngineUI` in Studio to edit it. The script's context menu provides **Compare with Engine Default**, **Reset to Engine Default**, and **Restore Deleted Interface**. Resetting restores both source code and default metadata (tags, attributes, `Disabled`, and `Archivable`).

- **Delta storage**: Unmodified defaults are omitted from saved scenes and exports; only edited scripts are written as overrides, and the engine supplies the rest at launch. Edited core scripts are stored under `EngineUI/` in the project folder.
- **Deleted defaults**: Deleting a built-in script persists via a `CoreOverlay` record under `EngineUI` that tracks deleted identities and the base versions of forked overrides. Older engines that cannot interpret a newer overlay preserve it untouched and refuse reset/restore actions that require parsing it.
- **Permissions and custom game UI**: User-edited core scripts run with the `GameCore` identity and remain subject to game capability checks. Moving a script under `EngineUI` grants no host privileges, and ordinary game scripts cannot access `EngineUI`. Place custom game interfaces in a player's `UI`, either as a `ScreenGui` moved there by a client script or as a package feature's UI scene (which mounts into every player's `UI` while the feature is enabled). Use [Astrux](ui.md#declarative-ui-with-astrux) for declarative UI when needed.
- **Startup order**: When a game's own scripts initialize, `EngineUI` scripts yield for that frame and then start one script per frame.

## Native core scripts

Default gameplay behaviors are implemented as Rust core scripts using the same public native API available to game code (`App`, systems, `WorldEdit`/`WorldRead`), and run for both Rust and Astra games.

| Identity | Description |
| --- | --- |
| `player/ControlModule` | Reads keyboard, gamepad, and package `Move`/`Jump` actions (including `Touch` bindings for the virtual stick and jump button) and writes control intent. |
| `player/VRControls` | VR locomotion, teleportation, and turning (part of `ControlModule`). |
| `character/Animate` | Drives character animation graphs and emotes (chat `/e wave`, `Player:PlayEmote`). |
| `character/CharacterSounds` | Footsteps by floor material, landings, falling wind, swimming, and locomotion cues. |

### Overriding or disabling core scripts

- **Ejecting to Astra**: Each native core script corresponds to an Astra script inside its package mapped in `package.json` under `"native"` (for example, `"Client/Animate": "character/Animate"`). When unmodified, the engine runs the native script without mounting Astra scripts. To customize one in Astra, create a project copy via Studio's **Edit a copy** under **Packages** or `asterune package eject` (writing to `Client/Packages/@asterune/character/Animate.client.astra`). The session then mounts your Astra copy and disables the native counterpart. Copying `VRControls` alone swaps the entire Astra `PlayerModule` tree in place of native `player/ControlModule`. An Astra `Animate` script receives `Player:PlayEmote` via `Player.EmoteRequested`.
- **Disabling a core script**: Disable a script in `asterune.json` under its package entry:

  ```json
  "@asterune/character": { "version": "^0.1", "off": ["Client/CharacterSounds"] }
  ```

  You can also use **Turn off** under Studio's **Packages** root or run `asterune package off @asterune/character/Client/CharacterSounds`. Neither the native script nor any Astra copy runs. The engine records disabled scripts on `Settings.NativesLeftOut` so clients match server configuration.
- **Custom Astra controls from scratch**: Set `Players.LocalPlayer.ControlsEnabled = false` and drive movement from a client script using `Player:Move` and the controlled `Object`'s `Movement.Jump`. The default on-screen stick and jump button come from `@asterune/character`'s `input.json`; define custom touch controls in your project's `input.json` (see [Touch input](mobile.md#touch-input)).
- **Customizing in Rust**: Omit a native core script with `app.remove_core_script("character/CharacterSounds")`, or replace it with `app.override_core_script("player/ControlModule", my_controls::install)`.

### Package ownership and shell behavior

Core scripts belong to specific packages (`@asterune/character` for controls, animation, and sounds; `@asterune/vr` for VR; `@asterune/hud` for nameplates, player list, and chat window; `@asterune/chat` for multiplayer chat) and run only when those packages are enabled. Shell scripts (menu, console, loading screen, notices, prompts, and chat bubbles) run in every game. The chat window appears offline, and appears in multiplayer whenever a chat relay (`Shared.Chat`) is present (see [Player chat](multiplayer.md#player-chat)).

Chat, prompts, and click interaction do not require a humanoid character:

- **Chat bubbles**: A player's chat message anchors above their controlled `Object` (or logs without a bubble if nothing is controlled). `Chat:Chat(origin, ...)` displays a bubble over `origin` on the local peer. Anchor position is resolved by `Chat:GetBubbleAnchor(origin)` (Rust `WorldRead::bubble_anchor`): a child `Object` named `ChatAnchor`, else the humanoid head bone, else the top of the bounding box.
- **Interaction reach**: Proximity prompt and click distances measure from the player's controlled `Object`, falling back to the camera when controlling nothing.
- **Custom bubble and prompt scenes**: Set `Chat.Bubble` or `Prompts.Card` to a UI scene path to replace the built-in visuals (leave empty for defaults). A bubble scene receives text in its `Message` label and color name in its root `Color` attribute (`Enum.BubbleColor`, e.g., `White` from `@asterune/chat`). A prompt card scene populates `Action`, `Object`, and `Key` labels and writes hold progress (`0` to `1`) to its root `Progress` attribute. Setting a prompt's `Style` to `Custom` suppresses built-in rendering so your scripts can drive UI from prompt events.

Rust game clients compile without the Astra VM and run native shell scripts (`shell/Menu`, `shell/Topbar`, `shell/Chat`, `shell/Loading`, and others), which obey `CoreOverlay` deletions identically. The native console `shell/Console` (`F9`) displays recent log lines without an Astra prompt.

### Tuning animations and sounds without ejecting

- **Animations**: Place a custom `AnimationGraph` inside a character to override `@asterune/character:Animations` while keeping the built-in `Animate` script driving its parameters (`Mode`, `Speed`, `ClimbSpeed`, `Jump`, and emote triggers), or eject the package and edit the graph in Studio.
- **Sounds**: Add a `CharacterSounds` folder inside the character with tuning attributes (`Enabled`, `Footsteps`, `Volume`, `WalkStride`, `ClimbStride`, `PitchJitter`, `FootstepVolume`), replacement cue `Sound` instances, and a `Footsteps` folder of per-material sound sets. Custom volumes set on cue `Sound` instances under `Head` are preserved.
