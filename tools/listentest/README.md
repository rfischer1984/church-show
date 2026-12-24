# Listen test

Plays a Listen test recording (Settings → Listen → Record) through Whisper, in 5-second stretches every
2.5 seconds as Listen would hear it live, and prints what it heard and what it would have suggested.

Needs CMake (whisper.cpp is C++) and a Whisper model from https://huggingface.co/ggerganov/whisper.cpp
(`ggml-base.en.bin`, 148 MB, or `ggml-large-v3-turbo-q5_0.bin`, 574 MB). The example below
keeps the model in `~/Library/Caches/ChurchShowListen`.

```bash
cargo run --release --manifest-path tools/listentest/Cargo.toml -- "<recording>.wav" ~/Library/Caches/ChurchShowListen/ggml-base.en.bin --songs "Amazing Grace; How Great Is Our God"
```

- `--songs "A; B"`: songs from the Church Show library (by title) to follow; their slides are numbered in order.
- `--lyrics file.txt`: instead, one slide per paragraph.
- References are checked against the KJV, so a passage that doesn't exist is never suggested.
- Set `NO_HINTS=1` to run without giving Whisper the song words as hints.
