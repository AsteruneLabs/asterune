# Display transform tables

`tony_mc_mapface.ktx2` is Tomasz Stachowiak's **Tony McMapface** display
transform, a 48³ RGB9E5 lookup table (zstd-supercompressed KTX2), used by
`Lighting.Tonemapper = Enum.Tonemapper.TonyMcMapface`.

- Source: <https://github.com/h3r2tic/tony-mc-mapface> (MIT), commit
  `909e51c8a74251fd828770248476cb084081e08c`.
- This file is the one Bevy ships
  (`crates/bevy_core_pipeline/src/tonemapping/luts/tony_mc_mapface.ktx2`, MIT
  OR Apache-2.0), converted from the upstream `.dds` as Bevy's
  `luts/info.txt` describes. It is used unmodified.

Decoded by `render/post/tonemap.rs` at start-up.

## Grading looks

`warm-film.cube` and `teal-orange.cube` are 17³ `.cube` lookup tables made for
this repository (a warm film curve with lifted blacks; a teal-shadow,
orange-highlight grade). A `ColorGrading` component's `LookupTable` names them as
`astasset://luts/warm-film` and `astasset://luts/teal-orange`, beside any
`.cube` file a place points at by path or URL. Parsed by `render/post/color_lut.rs`.
