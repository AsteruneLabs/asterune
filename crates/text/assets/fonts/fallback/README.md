# Fallback fonts

The fonts `text_metrics` falls back to for scripts IBM Plex Sans has no
letters for: IBM Plex Sans Arabic, Hebrew, JP, KR, SC and TC, from
[IBM/plex](https://github.com/IBM/plex) (`packages/plex-sans-*/fonts/complete/ttf`,
hinted where the package has hinted files), under the SIL Open Font License
in `OFL.txt`.

`InterKeys-Regular` and `InterKeys-SemiBold` hold the arrows and keyboard
symbols (⌘ ⌥ ⌃ ⇧ ⌫ ⌦ ⎋ ⇥ ↩ ⇞ ⇟ ␣) Plex has none of, so shortcuts read as
they do on a Mac without unpacking a CJK font for them: a subset of
[Inter](https://github.com/rsms/inter) 4.1 under the SIL Open Font License in
`Inter-OFL.txt`, made with

```sh
pyftsubset Inter-Regular.ttf --unicodes="U+2190-21FF,U+2300-23FF,U+2423" \
  --layout-features='*' --no-hinting --desubroutinize --name-IDs='*' \
  --output-file=InterKeys-Regular.ttf
```

Arabic and Hebrew come in all five interface weights; the CJK families, at
2.5–8 MB a weight, come in Regular and SemiBold only (Light and Medium faces
fall back to Regular, Bold to SemiBold).

Each is compressed with `zstd -19` and embedded by `src/text_metrics/fallback.rs`,
which unpacks a font the first time some text needs it. To replace one, drop
the new `.ttf` through the same command at the same name:

```sh
zstd -19 IBMPlexSansJP-Regular.ttf -o IBMPlexSansJP-Regular.ttf.zst
```
