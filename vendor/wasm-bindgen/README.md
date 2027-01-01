# wasm-bindgen (Asterune fork)

Upstream: <https://github.com/wasm-bindgen/wasm-bindgen> (MIT or Apache-2.0,
see the license files). This copy is the `wasm-bindgen` crate at 0.2.130,
spliced into the build by the workspace manifest's `[patch.crates-io]`. The
macro crates and the command-line tool are upstream's, at the same version.

## What was changed

`src/rt/marker.rs`: `MaybeUnwindSafe` holds for every type, and
`src/convert/closures.rs` asks no `UnwindSafe` of one-shot closures. The web player is
built with unwinding, because an Astra error unwinds to the script that caught
it, and there upstream takes only closures that are `UnwindSafe` as JavaScript
callbacks. `wgpu` 31 and `winit` 0.30 pass ones that are not, so neither
compiles. The bound is a lint, not a safety requirement: a panic in a callback
is still caught and thrown as a JavaScript error.

## Updating

Copy the new release's `src`, `build.rs` and `Cargo.toml` over this tree and
make the same changes. Drop the fork once `wgpu` and `winit` build for
`wasm32-unknown-unknown` with `-C panic=unwind`.
