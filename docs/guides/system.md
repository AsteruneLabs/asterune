# System services: OS, graphics settings, sockets, and store platforms

System services give scripts access to the OS, graphics settings, sockets, and store platforms. Each restricted operation lists its required [capability](capabilities.md). See also [Window](window.md) and [Files](files.md).

## OS

```luau
local OS = game:GetService("OS")

OS:SetClipboard("seed 1234")                   -- ClipboardWrite
local text = OS:GetClipboardAsync()            -- ClipboardRead (shipped tier)
OS:OpenUrl("https://example.com/patch-notes")  -- OpenUrl: http, https, mailto; player confirms
OS:SendNotification("Build finished", "Tap to return") -- shown only while the window is unfocused
OS:Quit()                                      -- invokes Window.CloseRequested handlers first

print(OS.Platform, OS.Locale, OS.TimeZone)     -- Enum.Platform.Linux, "en-US", "Europe/Amsterdam"
print(OS.Arguments)                            -- arguments following -- on the command line
local hardware = OS:GetHardwareInfo()          -- Cpu, Cores, Memory, Gpu, GpuBackend, VideoMemory
local power = OS:GetPower()                    -- { OnBattery, Percent } or nil on desktop

-- Process (shipped tier): spawns a subprocess and waits off the frame thread.
local result = OS:RunAsync("git", { "rev-parse", "HEAD" }, {
    Directory = Files.Game,                    -- FilePath or path string
    Environment = { GIT_PAGER = "cat" },
    Input = "",                                -- string or buffer written to stdin
    Timeout = 10,
})
print(result.Success, result.Code, result.Stdout, result.Stderr, result.TimedOut)
```

`SendNotification` returns whether a notification was shown. `OpenUrl` rejects schemes other than `http`, `https`, and `mailto`, and never runs on a server. Subprocesses start through the engine spawner so frames do not stall during process launch.

In Rust, `scene.os()` provides `set_clipboard`, `read_clipboard` (async call), `open_url` (async call returning whether the player confirmed), `notify`, `run(ProcessRequest)` (async call returning `SystemValue::Process`), `quit`, `arguments`, `platform`, `locale`, `time_zone`, `hardware`, and `power`.

## Graphics settings

The `Graphics` service reads and writes the player's graphics settings from the engine menu. Changes are validated and persisted to the player's settings file.

```luau
local Graphics = game:GetService("Graphics")
Graphics.QualityLevel = Enum.GraphicsQuality.Low
Graphics.AntiAliasing = Enum.AntiAliasing.FXAA
Graphics.VSync = false
Graphics.FrameCap = 144                        -- 10 or higher; 0 disables the cap
Graphics.RenderScale = 0.75                    -- 0.25 to 1.0; 0 uses the quality preset default

-- Per-effect overrides: "on", "off", or "auto" (defer to quality preset).
Graphics.Shadows = "on"
Graphics.AmbientOcclusion = "off"
Graphics.IndirectLight = "on"                  -- screen-space indirect lighting
Graphics.GlobalIllumination = "auto"           -- dynamic GI
Graphics.VolumetricFog = "on"
Graphics.Glow = "off"
Graphics.MsaaSamples = 4                       -- 2, 4, or 8; 0 uses the quality preset default
Graphics.VSyncMode = "mailbox"                 -- "fifo", "adaptive", or "mailbox" when VSync is on
Graphics.Upscaler = "spatial"                  -- "temporal", "spatial", or "auto"

-- Access any setting by key, including settings without a dedicated property.
local settings = Graphics:GetSettings()        -- { quality = "high", vsync = true, frameCap = "144", ... }
Graphics:SetSetting("vsync", false)
Graphics:SetSetting("renderScale", 75)          -- stored as a percentage
Graphics:SetSetting("reflectionQuality", "auto") -- "auto" restores the quality preset choice
local adapter = Graphics:GetAdapterInfo()      -- Name, Backend, VideoMemory (useful for first-run presets)
```

Available setting keys: `quality`, `vsync`, `frameCap`, `antiAliasing`, `renderScale`, `dynamicResolution`, `cloudQuality`, `rayTracing`, `reflectionQuality`, `shadows`, `ambientOcclusion`, `indirectLight`, `globalIllumination`, `volumetricFog`, `glow`, `msaaSamples`, `vsyncMode`, and `upscaler`. Dedicated servers have no graphics settings; offline play uses the local player's settings.

Behavior notes:

- Enabling `GlobalIllumination` or `VolumetricFog` at a quality level that normally disables it uses the next higher quality level's parameters.
- `IndirectLight` is gathered alongside ambient occlusion and enables AO unless `AmbientOcclusion` is explicitly set to `"off"`.
- `adaptive` VSync presents late frames immediately, trading screen tearing for lower stutter. `mailbox` VSync presents the newest completed frame on each refresh. Displays that support neither fall back to standard FIFO VSync.
- `spatial` upscaling replaces TAA with SMAA because spatial upscalers keep no temporal history. `temporal` upscaling switches to TAA.
- `MsaaSamples` is read at renderer startup.

In Rust, `scene.graphics()` returns an `Option` (`None` on a server) with `set_setting(name, value)` and `GraphicsRef::settings()`.

## Sockets

UDP sockets (including LAN broadcast for local discovery) and TCP connections. Requires the `Sockets` shipped-tier capability.

```luau
local Sockets = game:GetService("Sockets")

-- Broadcast and listen for LAN games.
local udp = Sockets:BindUdp(47800, { Broadcast = true }) -- port 0 or nil picks an ephemeral port
udp.Received:Connect(function(data, host, port) print(data, host, port) end)
udp:Broadcast(47800, "tower-lobby 1.2")
udp:Send("192.168.1.20", 47800, "join?")      -- string or buffer
print(udp.Port)
udp:Close()

-- Connect over TCP (yields until connected).
local tcp = Sockets:ConnectTcpAsync("example.com", 7000, { Timeout = 5 })
tcp.Received:Connect(function(data) end)
tcp.Closed:Connect(function(err) end)          -- nil when closed by peer without error
tcp:Send("hello\n")
print(tcp.Peer, tcp.Connected)
tcp:Close()
```

Limits: at most 64 open sockets per game, at most 64 KiB per UDP datagram, and at most 16 MiB queued in a TCP send buffer before `Send` rejects further writes. Sockets are polled once per frame, so incoming data fires signals on the following frame.

In Rust, `scene.sockets()` provides `bind_udp`, `send_to`, `broadcast`, `port`, `connect_tcp` (returning `SystemValue::Socket`), `send`, `close`, and `is_open`, with incoming events in `scene.read().socket_events_since(cursor)`.

## Store platforms

**GamePlatform** integrates with the store or launcher hosting the game (currently Steam). When no store platform is active, every call succeeds as a no-op so the same game code runs in Studio, on itch.io, and on Steam. Requires `GamePlatform` (shipped tier, enabled by default).

```luau
local Platform = game:GetService("GamePlatform")

print(Platform.PlatformName)                   -- "Steam", or nil
print(Platform.UserId, Platform.UserName)

if Platform:UnlockAchievement("FIRST_WIN") then  -- true only on initial unlock
    print("unlocked")
end
print(Platform:IsAchievementUnlocked("FIRST_WIN")) -- nil if unknown to the platform
Platform:SetPresence("status", "Level 3 — 2 of 4 players")
Platform:SetPresence("status", nil)            -- clears the key

Platform.OverlayChanged:Connect(function(open)
    if open then pause() end
end)
Platform:OpenOverlay("Achievements")           -- Friends, Achievements, Community, Players, Settings, Stats
```

In Rust, `scene.platform()` provides `name`, `user`, `unlock_achievement`, `achievement_unlocked`, `clear_achievement`, `set_presence`, `open_overlay`, and `overlay_open`, with overlay state changes in `scene.read().platform_events_since(cursor)`.

### Shipping on Steam

1. Place Valve's `steam_api` library from the Steamworks SDK in `redist/<target>/` inside your project:
   - `redist/windows-x86_64/steam_api64.dll`
   - `redist/linux-x86_64/libsteam_api.so`
   - `redist/macos-aarch64/libsteam_api.dylib`

   Export copies `redist/<target>/` alongside each client executable.
2. Define achievements in Steamworks; their API names are passed to `UnlockAchievement`.
3. When launched through Steam, the game loads the library and initializes Steamworks automatically. To test outside Steam, place `steam_appid.txt` containing your app ID in the working directory.

If the library is present but Steam fails to initialize (for example, Steam is not running or the app ID is invalid), the game logs the reason and continues without a store platform. The engine loads the Steamworks flat C API dynamically at runtime, so games without the library carry no Steam dependency.
