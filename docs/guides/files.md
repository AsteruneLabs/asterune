# Files

The `Files` service provides filesystem operations: read, write, append, list, stat, directory creation, move, copy, remove, and file watching. Each synchronous operation has a yielding `*Async` counterpart that runs off the frame thread, and `Open` provides file handles for seeking and streaming reads or writes. Astra and Rust share the same World filesystem provider so both languages see the same filesystem view.

## Roots

A `FilePath` consists of a root plus a `/`-separated relative path, or an absolute path.

| Root | Location | Capability |
|---|---|---|
| `Files.Saves` | Persistent save directory (synced on platforms with cloud save support) | `Saves` |
| `Files.Cache` | Cache directory (may be cleared by the user or OS) | `Saves` |
| `Files.Game` | Exported game directory (read-only) | `Saves` |
| `Files.Temp` | Per-run temporary directory, cleaned by the OS | `Saves` |
| `Files.Home`, `Documents`, `Desktop`, `Downloads` | User profile directories | `RawFiles` |
| `Files:Path("/any/absolute/path")` | Arbitrary disk path | `RawFiles` |

`Saves` is a game-tier capability. `RawFiles` is a shipped-tier capability and enabled by default, so shipped game scripts can access disk paths while scripts sent by a server are restricted to game roots ([Capabilities](capabilities.md)). Relative paths cannot escape their root: `..` traversal past the root and symlinks resolving outside the root are rejected.

`Files.Saves` and `Files.Cache` are each capped by the project's file quota (1 GiB by default, configured in **Project Settings → Capabilities**). A single read returns at most 256 MiB; use `Open` to read larger files incrementally. Writes are atomic, replacing the target file whole so a crash mid-write leaves the previous version intact.

**Project Settings → Capabilities** displays the local save directory path and provides a button to open it. Playtests use the same directories as exported builds.

## Astra

```luau
local Files = game:GetService("Files")
local saves = Files.Saves

saves:Write("slots/1.json", text)            -- string or buffer; creates parent directories
saves:WriteJson("settings.json", { Volume = 0.8 })
saves:Append("log.txt", "started\n")
local text = saves:Read("slots/1.json")      -- errors if missing
local settings = saves:ReadJson("settings.json")
print(saves:Exists("slots/1.json"), saves:IsFolder("slots"))
for _, info in saves:List("slots") do
    print(info.Name, info.Size, info.Modified, info.IsFolder)
end
saves:MakeFolder("screens")
saves:Move("slots/1.json", "slots/old.json")
saves:Copy("slots/old.json", Files.Documents:Child("backup.json"))
saves:Remove("screens", true)                 -- true removes a directory and its contents

-- Off-thread async equivalents; yield the calling thread until complete.
local big = saves:ReadAsync("world.bin")
saves:WriteAsync("world.bin", buffer.create(1024))
local listing = saves:ListAsync("slots")
-- Cancel a pending call by canceling its thread: task.cancel(thread).

-- Child paths and path components.
local slot = saves:Child("slots/2.json")
print(slot.Name, slot.Path, slot.Root, slot.FullPath, slot.Parent)
slot:Write("{}")                              -- operates on the FilePath directly

-- Open file handles: modes r, w, a, r+, w+, rw.
local log = Files:Path("/var/log/game.log"):Open("r")
log:Seek(-4096, "end")                        -- "set" (default), "cur", "end"
for line in log:Lines() do print(line) end
log:Close()

-- Watch for external changes (polled twice per second).
local watch = saves:Watch("mods", function(path, exists) print(path, exists) end)
watch:Stop()
```

### Pickers

File pickers prompt the user to select files or directories and return `FilePath` values that the game may read and write regardless of its other file capabilities. Pickers require the `FilePickers` capability.

```luau
local opened = Files:PickOpenAsync({ Title = "Open level", Filters = { "*.lvl" }, Multiple = true })
for _, file in opened do print(file.Name, #file:Read()) end
local target = Files:PickSaveAsync({ Name = "level.lvl", Filters = { "*.lvl" } })
if target then target:Write(levelText) end
local folder = Files:PickFolderAsync({ Folder = Files.Documents })
```

A canceled picker returns an empty list or `nil`. Windows and macOS display native OS dialogs; Linux invokes `zenity` and falls back to `kdialog`, erroring if neither is installed.

In web builds, pickers use browser dialogs and can only be invoked directly from a click or key press; calling them at any other time errors. The game operates on in-memory copies, so writing to a picked file triggers a browser download when the file closes. `PickSaveAsync` does not show a dialog; writing to the returned path triggers a download immediately.

### Save slots

`@asterune/saves` provides structured save slots backed by `Files.Saves`, with a matching Rust API:

```luau
local Saves = require("@asterune/saves")
Saves:Write("autosave", { Level = 3, Coins = 120 }, { Title = "Level 3", Thumbnail = true })
for _, slot in Saves:ListSlots() do print(slot.Slot, slot.Title, slot.Saved, slot.Thumbnail) end
local data = Saves:Read("autosave")          -- nil if the slot does not exist
Saves:Delete("autosave")
```

Each slot is stored under `slots/<slot>/` with `data.json`, `info.json` (title and timestamp), and an optional `thumbnail.png` (`Thumbnail = true` captures the window and requires the `Window` capability; passing a string writes raw PNG bytes).

## Rust

```rust
use asterune::prelude::*;
use asterune::world_api::{FileRoot, FilesMut, OpenMode};

fn save(mut scene: WorldEdit) -> Result {
    let mut files = scene.files();
    let at = FilesMut::at(FileRoot::Saves, "slots/1.json")?;
    files.write(&at, br#"{"level":3}"#)?;
    let text = files.read_text(&at)?;
    for info in files.list(&FilesMut::at(FileRoot::Saves, "slots")?)? {
        info!("{} {}", info.name, info.size);
    }
    let call = files.read_async(at.clone()); // produces a SystemResult under `call`
    Ok(())
}
```

`write_async`, `append_async`, `list_async`, `copy_async`, and the pickers (`pick_open`, `pick_save`, `pick_folder`) return a `SystemResult` in `scene.read().system_results_since(cursor)`; call `cancel(call)` to abort a pending operation. File handles expose `open`, `read_from`, `write_to`, `seek`, and `close`. `watch` reports `FileChange` events in `scene.read().file_changes_since(cursor)`.

`asterune::core_scripts::saves` (`list_slots`, `write`, `read`, `delete`) reads and writes the same slot layout as `@asterune/saves`.

For Rust code using `std::fs` directly, `asterune::paths::{saves, cache, config}()` return the same directories used by `Files.Saves` and `Files.Cache`.
