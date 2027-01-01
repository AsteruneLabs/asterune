# Window

The `Window` service manages the game window on client builds (dedicated servers have no window). Reading properties requires no capability; mutating window state requires the `Window` capability ([Capabilities](capabilities.md)). The engine applies writes once per frame and reads back the actual state from the window manager so scripts do not conflict with player resizes.

## Astra

```luau
local Window = game:GetService("Window")

Window.Title = "Tower — Level 3"
Window.WindowMode = Enum.WindowMode.Borderless   -- Windowed, Borderless, Fullscreen, ExclusiveFullscreen
Window.Size = Vector2.new(1600, 900)             -- client area in logical pixels
Window.MinSize = Vector2.new(800, 450)
Window.Resizable = true
Window.Maximized = false
Window.Position = Vector2.new(100, 80)           -- nil where the OS does not expose position (Wayland)
Window:SetIcon("asset://ui/icon.png")            -- nil resets to the default game icon
Window:SetCursorImage("asset://ui/cursor.png", Vector2.new(4, 4)) -- nil resets to the system arrow
Window:RequestAttention()                        -- flash the taskbar entry or bounce the dock icon

print(Window.Focused, Window.Minimized, Window.Shown, Window.Monitor, Window.ContentScale)
for _, monitor in Window.Monitors do
    print(monitor.Name, monitor.Resolution, monitor.RefreshRate, monitor.Scale, monitor.Primary)
end

Window.Resized:Connect(function(size) end)
Window.FocusChanged:Connect(function(focused) end)
Window.MonitorChanged:Connect(function(monitor) end)

-- Dropped files arrive as readable FilePaths (FullPath requires RawFiles).
Window.FilesDropped:Connect(function(files)
    for _, file in files do print(file.Path, #file:Read()) end
end)

-- Captures the next frame as PNG bytes, scaled to at most MaxSize pixels on its longest side.
local png = Window:CaptureAsync({ MaxSize = 320 })
```

`Focused`, `Minimized`, `Shown`, `Monitor`, `Monitors`, and `ContentScale` are read-only.

### Closing

When any script connects to `CloseRequested`, closing the window fires that signal so your script can run shutdown work before calling `OS:Quit()`. A handler that errors or runs longer than 5 seconds does not prevent the window from closing.

```luau
Window.CloseRequested:Connect(function()
    if unsaved then
        Saves:Write("autosave", state)
    end
    game:GetService("OS"):Quit()
end)
```

`OS:Quit()` also invokes `CloseRequested` handlers first so save and cleanup logic can live in one place.

## Rust

```rust
use asterune::prelude::*;
use asterune::world_api::{WindowEvent, WindowMode};

fn setup(mut scene: WorldEdit) -> Result {
    let mut window = scene.window()?;
    window.set_title("Tower".into())?;
    window.set_mode(WindowMode::Borderless)?;
    window.set_size(Vec2::new(1600.0, 900.0))?;
    window.hold_close(true); // CloseRequested: keep the window open until scene.os().quit()
    Ok(())
}

fn watch(scene: WorldEdit, mut cursor: Local<u64>) {
    let (events, next) = scene.read().window_events_since(*cursor);
    *cursor = next;
    for event in events {
        if let WindowEvent::CloseRequested = event { /* save, then scene.os().quit() */ }
    }
}
```

`scene.read().window()` exposes the same read-only state (`title()`, `size()`, `monitors()`, etc.). `window.capture(Some(320))` returns a `SystemValue::Bytes` (PNG) keyed by its call ID in `scene.read().system_results_since(cursor)`.

## Remembered placement

Games reopen where the player left them. Size, position, monitor, maximized state, and fullscreen state are stored under `window` in the game's `settings.json` (debounced while moving and saved on close). On launch, the saved monitor is reused if still connected; otherwise the primary monitor is used. A window larger than the monitor shrinks to fit, and a position that would place the title bar off-screen is centered. Disable this behavior in **Project Settings → Application → Remember window** (`app.rememberWindow`).

Studio persists its windows in the same way: editor projects share one placement under `studioWindow`, and the Home window uses `studioHomeWindow`.

Runs launched with `ASTERUNE_RESOLUTION`, or in headless, embedded, or VR modes, neither read nor write saved placement so captures and benchmarks remain deterministic.

## Platform limits

- Wayland: The compositor controls window placement, so `Position` returns `nil`. Setting `Position` or `ExclusiveFullscreen` (which falls back to `Fullscreen`) is ignored with a single warning per session. Remembered position is not restored; size, maximized state, and fullscreen state are restored.
