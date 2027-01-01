These fixtures are a generated 440 Hz sine wave, lasting 0.5 seconds at 48 kHz
in stereo. They contain no recorded or third-party music. Tests use the short
files for memory playback. The `tone-stream` variants have a 530,000-character
comment tag, creating valid files above the 512 KiB streaming threshold while
keeping their audio short enough to check loop boundaries.

Generated using FFmpeg:

```sh
ffmpeg -f lavfi -i sine=frequency=440:sample_rate=48000:duration=0.5 -map_metadata -1 -ac 2 -c:a pcm_s16le tone.wav
ffmpeg -i tone.wav -map_metadata -1 -c:a flac tone.flac
ffmpeg -i tone.wav -map_metadata -1 -c:a libmp3lame -b:a 128k tone.mp3
ffmpeg -i tone.wav -map_metadata -1 -c:a libvorbis tone.ogg
```

For each streaming variant, write an FFmetadata file containing
`;FFMETADATA1`, a newline, and `comment=` followed by 530,000 `A` characters.
Add `-f ffmetadata -i metadata.ffmeta -map 0:a -map_metadata 1` to the
corresponding command in place of `-map_metadata -1`.

To also verify a local music file through the mixer (including a seek near its
end and a loop back to the introduction), run from the engine workspace:

```sh
ASTERUNE_TEST_AUDIO_FILE=/path/to/music.flac cargo test -p asterune-audio supplied_music_file -- --ignored --nocapture
```
