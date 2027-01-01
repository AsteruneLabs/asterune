# Studio startup architecture

Studio draws the first frame while background threads initialize the 3D renderer.

## Window startup sequence

1. At process start, `i18n::prepare` loads the language catalog on a background thread. Once early-exit checks have passed, `open_device_early` initializes the graphics device on another background thread in parallel with window creation and UI script host setup.
2. The window renders its UI using `UiGfx`, the 2D-only renderer also used by Home and dialogs, initialized on a device created with capabilities for the full renderer (`UiGfx::new_before_full`).
3. The full 3D renderer (`Gfx`) builds on a dedicated background thread (`app/renderer_build.rs`), compiling shaders and pipelines across worker threads that yield to UI pipeline compilation (`pipeline_cache::give_way`). Once ready, it wakes the event loop and takes over the window between frames, preserving all GPU resources uploaded by the UI, and displays the 3D viewport. Until takeover completes, the viewport stays in the `opening` state: blank initially, then displaying a status line after 0.5 seconds.
4. The place loads asynchronously from startup. Its instances appear in the 3D viewport once both place loading and `Gfx` construction finish.

When a color filter or high-contrast mode is active, the full renderer builds first on the early device because `UiGfx` does not apply those filters.

Closing a window does not wait for an in-progress renderer build. Once unsaved work is handled, the process terminates immediately (`shell::finish_process`) or replaces itself with the next process, bypassing exit handlers that could crash if a graphics driver is still compiling pipelines on a background thread.

Studio UI scripts are compiled to bytecode once per build (`bytecode_cache.rs`) and compiled to native machine code after their first execution (`defer_native_code`). Garbage collection is suspended until startup finishes (`hold_gc`) because objects allocated during initialization remain live.

## Transitioning from Home to a project

The Home window opens its graphics device with full-renderer capabilities but does not construct `Gfx`, avoiding over 1 GiB of GPU memory for a project that may never be opened. Selecting a project opens it in the same process: Studio's editor window starts on the existing device (`shell::run_ui_then`), and the Home window stays visible until Studio renders its first frame.

Transitions that require a prompt or process isolation (opening a project targeting another SDK version, opening a project already locked by another Studio instance, or restarting to apply an update) spawn a new process instead, as do all transitions leaving a project (`home/launch.rs`).

## Splash screen

The splash screen appears only when startup takes longer than 0.5 seconds (such as the first launch of a new build when the graphics driver recompiles shader pipelines). A ready window does not wait for a splash screen that has not yet been shown. Once displayed, the splash screen remains visible for at least 0.4 seconds to avoid a brief flash. Users can disable it under **Settings → General**.

## Measuring startup time

`tools/studio-bench/startup.py` launches a release build repeatedly with isolated settings and caches and reports the elapsed time to each startup milestone. On Linux it runs inside a dedicated compositor; on macOS it runs in a window that must remain visible.

- `--project`: opens a project directly.
- `--from-home`: opens a project via the Home page.
- `--cold`: starts with empty caches.
- `--update`: simulates the first launch of a newly updated build.

Milestone timestamps are written to the file specified by `ASTERUNE_STARTUP_TRACE` whenever `asterune_log::startup::mark` runs. Setting `ASTERUNE_HOME_OPENS_AFTER` causes Home to open its selected project automatically after a delay so the Home-to-project transition can be benchmarked.
