# Gameplay services and official packages

This guide covers core engine services used across gameplay scripts (`Time`, `Tweens`, `Tags`, `Storage`, `Localization`, `Assets`, `Log`, `Settings`, `History`, and `Reflection`) along with the bundled `@asterune/*` packages.

## Frame loop and scheduling (`Time`)

`game:GetService("Time")` exposes frame-loop events in deterministic stage order:

1. `BeforeSimulation(dt)`
2. `PhysicsStep(dt, tick)` (fixed tick)
3. `AfterPhysicsStep(dt, tick)` (fixed tick)
4. `BeforeAnimation(dt)`
5. `Update(dt)` (run gameplay and move camera targets here)
6. `Render(dt)` (final `Camera.Transform` is ready; pose viewmodels and screen overlays here)

Use `Time:BindRender(priority, callback)` to order render-stage callbacks explicitly; it returns a `RenderBinding` with `Connected` and `Disconnect()`.

```luau
local Time = game:GetService("Time")

local binding = Time:BindRender(100, function(dt)
	updateViewmodel(world.CurrentCamera.Transform, dt)
end)
```

Read simulation clock state through `Time.Now`, `Time.Running`, `Time.Editing`, `Time.FixedDeltaTime`, `Time.FixedTickRate`, `Time:GetFixedTick()`, `Time:GetFixedAlpha()` (interpolation alpha between physics ticks), and `Time:GetSchedule()`.

## Interpolation and damping (`Tweens`)

Animate instance and component properties with `game:GetService("Tweens")`:

```luau
local Tweens = game:GetService("Tweens")

local info = TweenInfo.new(
	0.6,
	Enum.EasingStyle.Cubic,
	Enum.EasingDirection.Out,
	0,     -- repeatCount (-1 for infinite)
	false, -- reverses
	0      -- delayTime
)

local tween = Tweens:Create(door, info, { LocalPosition = Vector3.new(0, 3, 0) })
tween.Completed:Connect(function(state)
	print("Tween finished:", state)
end)
tween:Play()
```

`Tween` provides `Play()`, `Pause()`, `Cancel()`, `PlaybackState`, and `Completed(playbackState)`.

For stateless easing or frame-rate-independent smoothing in update loops:

- `Tweens:GetValue(alpha, easingStyle, easingDirection)`: Evaluates any easing curve at `alpha` (`0` to `1`).
- `Tweens:SmoothDamp(current, target, velocity, smoothTime, maxSpeed?, deltaTime?)`: Critically damped spring interpolation for `Vector3` values, returning `(newValue, newVelocity)`.

## Tagging instances (`Tags`)

Group unrelated instances across the scene hierarchy without changing their parent tree using `game:GetService("Tags")` and instance tag methods (`AddTag`, `RemoveTag`, `HasTag`, `GetTags`, `ClearTags`):

```luau
local Tags = game:GetService("Tags")

local function watchHazard(part: Instance)
	-- attach behavior
end

for _, part in Tags:GetTagged("Hazard") do
	watchHazard(part)
end
Tags:GetAddedSignal("Hazard"):Connect(watchHazard)
Tags:GetRemovedSignal("Hazard"):Connect(function(part)
	-- clean up
end)
```

Call `Tags:GetAllTags()` to list every active tag in the scene. In Studio's **Explorer**, filter tagged instances with `tag:Hazard` or `is:tagged`.

## Key-value persistence (`Storage`)

Store persistent key-value data through `game:GetService("Storage")` (`Storage:Open(name, scope?)` returns a `Store`):

```luau
local Storage = game:GetService("Storage")
local profiles = Storage:Open("PlayerProfiles", "v1")

profiles:Set("user_42", { coins = 120, level = 4 })
local data = profiles:Get("user_42")

profiles:Update("user_42", function(old)
	old = old or { coins = 0, level = 1 }
	old.coins += 25
	return old
end)

local visits = profiles:Increment("total_visits", 1)
profiles:Delete("temp_key")
```

For local player save slots with titles and automatic window thumbnails, use [`@asterune/saves`](#asterunesaves) or [`Files.Saves`](files.md).

## Localization (`Localization` and `TranslationTable`)

Translate game strings using `TranslationTable` instances and `game:GetService("Localization")`:

```luau
local Localization = game:GetService("Localization")

local tableInst = Instance.new("TranslationTable", game.Shared)
tableInst:Set("ui.play", "en", "Play")
tableInst:Set("ui.play", "es", "Jugar")
tableInst:Set("ui.greeting", "en", "Welcome, {name}")

local translator = Localization.Translator
print(translator:Text("ui.play"))
print(translator:Text("ui.greeting", { name = "Alex" }))
```

- **`Localization`**: Exposes `LocaleId`, `SystemLocaleId`, `Translator`, and `TranslatorFor(playerOrLocale)`.
- **`Translator`**: `Locale`, `Text(key, args?)` (falls back to `key` if untranslated), and `Find(key, args?)` (returns `nil` if missing).
- **`TranslationTable`**: `Set(key, locale, text)`, `Get(key, locale)`, `Remove(key)`, `RemoveAll()`, `Keys()`, and `Locales()`.

## Preloading assets (`Assets`)

Preload textures, audio, meshes, or whole instance subtrees before showing a level through `game:GetService("Assets")`:

```luau
local Assets = game:GetService("Assets")

Assets:Preload({ world.BossArena, "asset://Images/Splash.png" }, function(contentId, status)
	print(contentId, status)
end)

local status = Assets:GetStatus("asset://Images/Splash.png")
local pendingShaders = Assets:GetPendingShaderCount()
```

`Assets` also provides `GetTextureGraphOutput(graph, output, parameters?)` (see [Editor tools → Texture graphs](editor-tools.md#texture-graphs)) and `CreateEditableImage(options?)` (see [Building user interfaces → Procedural images](ui.md#procedural-images-editableimage)).

## Logs, settings, history, and reflection

- **`Log`** (`game:GetService("Log")`): Read buffered output with `Log:History()`, clear with `Log:Clear()`, or subscribe to `Log.Message(text, level)`.
- **`Settings`** (`game:GetService("Settings")`): Access project and client setting categories (`Accessibility`, `Audio`, `Controls`, `Graphics`, `Interface`, `Network`, `Physics`, `Players`, `Streaming`, `VR`) or read/write values via `Settings:Get(key)` and `Settings:Set(key, value)`.
- **`History`** (`game:GetService("History")`): Undo/redo stack for Studio plugins and editor scripts (`CanUndo`, `CanRedo`, `UndoLabel`, `RedoLabel`, `Undo()`, `Redo()`, `Undone`, `Redone`).
- **`Reflection`** (`game:GetService("Reflection")`): Runtime class metadata (`ClassIsA`, `GetClass`, `GetClasses`, `GetFamilies`, `CanParent`, `GetAcceptedChildren`, `GetHome`, `GetThreadSafety`).

## Bundled `@asterune/*` packages

Asterune bundles five optional runtime packages that install offline with `asterune package add @asterune/<name>`. Each runs a fast native Rust implementation by default and can be ejected to Astra for customization (see [Packages and Studio plugins](packages.md)):

### `@asterune/saves`

Manages local save slots under `Files.Saves` (`slots/<slot>/{data.json, info.json, thumbnail.png}`) with atomic replacement:

```luau
local Saves = require("@asterune/saves")

Saves:Write("slot1", { chapter = 2, gold = 340 }, {
	Title = "Harbor Gate",
	Thumbnail = true, -- captures the game window (max 320 px); false removes thumbnail; string writes PNG bytes
})

local data = Saves:Read("slot1")
for _, slot in Saves:ListSlots() do
	print(slot.Slot, slot.Title, slot.Saved, slot.Thumbnail)
end
Saves:Delete("slot1")
```

In Rust games, use `asterune::core_scripts::saves`.

### `@asterune/chat`

Provides server-relayed multiplayer chat (`Shared.Chat`), enforcing a 200-character limit, control-character stripping, rate limiting (burst of 5 messages, then 1 per second), and automatic overhead chat bubbles via `Chat:Chat`:

- `Shared.Chat.Chatted`: Fires `(player, message)` on server and clients.
- `Shared.Chat.System`: Server broadcasts system notices (`Shared.Chat.System:Fire("Match starts in 5s")`).
- `Shared.Chat.Submitted`: Fired by the client chat UI when a player sends a line.
- `Shared.Chat.Filter`: Set `Filter.OnInvoke = function(player, message) return filteredOrNil, reason? end` on the server to moderate, rewrite, or drop messages.

Requires `@asterune/hud` for the chat window UI (installed automatically as a dependency).

### `@asterune/hud`

Supplies the default in-game nameplates, player list, and chat window. Toggle individual pieces from either the server (replicated to all clients) or a client script:

```luau
local Hud = require("@asterune/hud")
Hud.PlayerList.Enabled = false
Hud.Nameplates.Enabled = false
```

### `@asterune/character` and `@asterune/vr`

- `@asterune/character`: Default mannequin body, spawning, controls, orbit/first-person camera, animation graph, and locomotion sounds (see [Characters](characters.md)).
- `@asterune/vr`: Headset locomotion, comfort settings, in-VR menus, and tracked hand models (see [VR](vr.md)).
