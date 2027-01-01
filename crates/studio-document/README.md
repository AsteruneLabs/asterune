# Studio document

History, selection, edits, previews, imports and serialization without a renderer
or windowing stack. `StudioDocument` uses central English messages and atomic
asset writes. `Document<P>` uses an application's `Policy`.

```rust
use asterune_game_core::instance::object::Recipe;
use asterune_studio_document::StudioDocument;

# fn main() -> anyhow::Result<()> {
let mut document = StudioDocument::blank();
let wall = document.insert_object(Recipe::Block, None)?;
document.rename(wall, "Wall")?;
assert_eq!(document.undo_label(), Some("Rename to Wall"));
document.undo()?;
assert_eq!(document.arena().get(wall).unwrap().name, "Block");
# Ok(())
# }
```

`Policy` supplies message translation and list formatting, an optional project
asset root, and the writer for installed model dependencies. It has no mutable
registration or initialization order. Studio's adapter uses the active UI
language, the current project's asset root, and its own-write disk-watcher
notification. The default policy works in independent tools and tests.

Use `import_model_with_assets` to pass an asset root explicitly. Importing a
textured model installs its dependencies before committing the document edit.
Write failures remove files that import created and preserve the document and
history. Undo removes the imported instances; installed project assets remain
available for reuse. A custom asset writer must preserve the atomic writer's
failure contract.

`arena()` is read-only. Apply changes through the edit/transaction methods so
validation, stable IDs, undo history and change notifications stay together.
`to_astx()` saves the full document; `to_astx_authored()` excludes unchanged
engine defaults. The runtime and document use the same `core-scripts` bundle
and overlay definitions.

From the repository root:

```sh
node engine/scripts/test.mjs document
cargo test -p asterune-studio-document --doc
python3 scripts/check_document_boundary.py
```

The boundary check includes production, build and test dependencies on all
targets and rejects `asterune-engine`, wgpu and winit.
