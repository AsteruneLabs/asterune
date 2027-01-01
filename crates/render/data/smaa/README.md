# SMAA lookup tables

`area.bin` and `search.bin` are the precomputed tables of the reference SMAA
implementation (<https://github.com/iryoku/smaa>, `Textures/AreaTex.h` and
`Textures/SearchTex.h`), unchanged: the headers' byte arrays written out raw.

- `area.bin`: 160 x 560, two channels a texel (`Rg8Unorm`), rows top first.
- `search.bin`: 64 x 16, one channel a texel (`R8Unorm`), rows top first.

They are read by `src/render/post/smaa.rs`. `LICENSE.txt` is the reference
implementation's licence.
