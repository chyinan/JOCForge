# Quick start

Install Rust and Cargo, then install the CLI:

```sh
cargo install jocforge --locked
```

[Install from crates.io](crates-io.md) also covers `cargo add jocforge` and the five published crates.

Or build this repository:

```sh
git clone https://github.com/chyinan/JOCForge.git
cd JOCForge
cargo install --path crates/jocforge-cli --locked
```

The `encode` command reads 48 kHz ADM BWF with 16-bit or 24-bit integer PCM. If an audioTrackUID declares bitDepth, it must match the WAV sample width.

If the WAV contains spare physical tracks, its CHNA must explicitly mark those tracks with `AT_00000000_00`. The encoder skips those tracks, not tracks merely containing silence. Missing CHNA rows do not mark tracks as unused.

Encode the ADM BWF to 5.1 at the default 1024 kbps. JOCForge requires absolute paths; `$PWD` works in PowerShell and POSIX shells:

```sh
jocforge encode "$PWD/input.adm.wav" "$PWD/output.ec3"
```

With OpenJOC installed, inspect the result:

```sh
openjoc inspect output.ec3 --emdf
```

For Flat 7.1 at the default 1664 kbps, use a fresh empty directory and the `.candidate.ec3` suffix:

```sh
mkdir flat7x
jocforge encode "$PWD/input.adm.wav" "$PWD/flat7x/mix.candidate.ec3" --joc-layout flat7x
```

![JOCForge CLI](assets/cli-help.png){ .jocforge-hero }

Layout, substream, carriage and container flags are in the encoding pages. `jocforge encode --help` lists them.

## Fixed-speaker PCM

Build the CLI from this checkout. For a 48 kHz 7.1.4 speaker mix in WAVE, request the 5.1 reconstruction profile at 1024 kbps. Relative paths resolve from the current directory.

```sh
jocforge encode-pcm input.wav output.ec3 --channel-layout 7.1.4 --joc-layout idx3 --data-rate 1024
```

For headerless interleaved PCM, specify the sample format and rate. This example writes one second of 480 Hz tone to the front-left channel of a 7.1.4 mix. Run it in a directory with a fresh output name.

```sh
python -c "import struct, pathlib; pathlib.Path('tone.pcm').write_bytes(b''.join(struct.pack('<12f', 0.125 if i%100<50 else -0.125, *([0.0]*11)) for i in range(48000)))"
jocforge encode-pcm tone.pcm tone.ec3 --input-format f32le --sample-rate 48000 --channel-layout 7.1.4
```

Supported sample formats are signed 16-bit, packed 24-bit, signed 32-bit and 32-bit float. The raw format names are `s16le`, `s24le`, `s32le` and `f32le`. Each float sample must be finite and in the range −1 to +1 inclusive.

For raw PCM or WAVE with a zero or absent speaker mask, `--channel-layout` selects the default slot order below. A nonzero WAVE speaker mask declares the physical slots in ascending bit order. To declare another physical order, supply all roles in sequence, for example `--channel-order FL,FR,FC,LFE,BL,BR,SL,SR,TFL,TFR,TBL,TBR` for a 7.1.4 file with back channels before sides. When a nonzero mask is present, it must agree with every explicit slot.

| Layout | Default slots after FL,FR,FC,LFE,SL,SR |
|---|---|
| 5.1 | — |
| 7.1 | BL,BR |
| 5.1.2 | TML,TMR |
| 5.1.4 | TFL,TFR,TBL,TBR |
| 7.1.2 | BL,BR,TML,TMR |
| 7.1.4 | BL,BR,TFL,TFR,TBL,TBR |
| 7.1.6 | BL,BR,TFL,TFR,TML,TMR,TBL,TBR |
| 9.1.4 | BL,BR,WL,WR,TFL,TFR,TBL,TBR |
| 9.1.6 | BL,BR,WL,WR,TFL,TFR,TML,TMR,TBL,TBR |

In 5.x, a complete rear pair (`BL,BR`) may replace the side pair. Front wide and front-left/right-of-center are distinct roles. For roles outside the WAVE mask vocabulary, use a file with an explicit slot order or the layout's default order and a zero mask.
