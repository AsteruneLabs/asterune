# Studio in a browser

Web Studio lets you create, playtest, and export Astra projects in a browser. It requires a WebGPU-capable browser on a desktop GPU.

## Hosting

Upload a prebuilt Web Studio bundle (or build one from source via [Studio and deployment builds](../technical/deployment-builds.md#web-studio)) to any HTTPS static host. No special HTTP headers or backend services are required.

To test a bundle locally:

```sh
asterune-studio serve ./studio-web
```

Textures for built-in materials (about 2 MB each) are downloaded on demand the first time a material is rendered or exported. Until loaded, the material renders with its flat base color.

## Project storage

Projects are stored locally in browser origin storage for the site's URL. Data is never uploaded, so projects do not sync across browsers or machines, and clearing site data deletes them.

- **Open project…** copies a local project folder into browser storage without modifying the original files on disk. Because browsers cannot enumerate empty directories, empty folders are omitted.
- **Download** (available from the project menu and Home) packages the project as a `.zip` archive that desktop Studio can open after extraction.
- Only one browser tab can run Studio per origin at a time.

When importing multi-file models (such as a `.gltf` with its `.bin`, or an `.obj` with its `.mtl` and textures), select all referenced files together in the file picker, because browser pages can read only explicitly selected files.

## Limitations

Studio in a browser does not support:
- Rust projects, native modules, or VR.
- Local dedicated-server playtesting. Play mode runs inside the viewport on the same thread as Studio.
- Pausing script execution at breakpoints or runtime errors (due to sharing one thread with Studio). Log points work, and errors appear in Output.
- Exporting to targets other than Web (exported builds download as a `.zip`).
- Collaborate, automatic updates, connected mobile devices, MCP agents, or Blender import.
