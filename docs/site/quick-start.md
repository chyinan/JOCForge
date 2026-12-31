# Quick start

Install Rust and Cargo, then install the CLI:

```sh
cargo install jocforge --locked
```

[Install from crates.io](crates-io.md) also covers `cargo add jocforge` and the five published crates.

Python users can use the [Python API](python-api.md) instead of the CLI.

Or build this repository:

```sh
git clone https://github.com/chyinan/JOCForge.git
cd JOCForge
cargo install --path crates/jocforge-cli --locked
```

The `encode` command reads 48 kHz ADM BWF with 16-bit or 24-bit integer PCM. If an audioTrackUID declares bitDepth, it must match the WAV sample width.

DirectSpeakers beds can use a subset of 7.1.2, including center mono, stereo, 5.0, 5.1, 7.1 and 5.1.2. The encoder maps speakerLabel values to L, R, C, LFE, Ls/Rs (or Lss/Rss), Lrs/Rrs and Ltm/Rtm (or Lts/Rts), fills missing positions with silence and preserves object tracks. For smaller or multiple beds, each bed must start at zero, span the file, use unique speaker positions and omit explicit gain. Matching positions sum across beds and require headroom and matching DBMD fields.

For 7.1.4 and 9.1.6 beds, each top front (Ltf/Rtf) and top rear (Ltr/Rtr) speaker becomes a fixed object. The 9.1.6 front wides (Lw/Rw) add two more. Top middle (Ltm/Rtm) stays in the internal 7.1.2 bed. Allow for four or six extra scene objects respectively.

If the WAV contains spare physical tracks, its CHNA must explicitly mark those tracks with `AT_00000000_00`. The encoder skips those tracks, not tracks merely containing silence. Missing CHNA rows do not mark tracks as unused.

Encode the ADM BWF to 5.1 at the default 1024 kbps. The ADM `encode` command requires absolute paths; `$PWD` works in PowerShell and POSIX shells:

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

The [release CLI](https://github.com/chyinan/JOCForge/releases/latest) includes `encode-pcm`; building from source is optional. For a 48 kHz 7.1.4 speaker mix in WAVE, request the 5.1 reconstruction profile at 1024 kbps. Relative paths resolve from the current directory.

```text
jocforge encode-pcm input.wav output.ec3 --channel-layout 7.1.4 --joc-layout idx3 --data-rate 1024
```

For headerless interleaved PCM, specify the sample format and rate. This example writes one second of 480 Hz tone to the front-left channel of a 7.1.4 mix. Run it in a directory with a fresh output name.

```text
python -c "import struct, pathlib; pathlib.Path('tone.pcm').write_bytes(b''.join(struct.pack('<12f', 0.125 if i%100<50 else -0.125, *([0.0]*11)) for i in range(48000)))"
jocforge encode-pcm tone.pcm tone.ec3 --input-format f32le --sample-rate 48000 --channel-layout 7.1.4
```

Supported sample formats are signed 16-bit, packed 24-bit, signed 32-bit and 32-bit float. The raw format names are `s16le`, `s24le`, `s32le` and `f32le`. Each float sample must be finite and in the range −1 to +1 inclusive.

For raw PCM or WAVE with a zero or absent speaker mask, `--channel-layout` selects the default slot order below. A nonzero WAVE speaker mask declares the physical slots in ascending bit order. To declare another physical order, supply all roles in sequence, for example `--channel-order FL,FR,FC,LFE,BL,BR,SL,SR,TFL,TFR,TBL,TBR` for a 7.1.4 file with back channels before sides. When a nonzero mask is present, it must agree with every explicit slot.

For WAVE input, you can omit `--channel-layout` if a nonzero speaker mask or a complete `--channel-order` uniquely identifies a supported layout. Raw PCM always requires `--channel-layout`, even with a complete `--channel-order`. The file path measures programme loudness in a first pass (BS.1770-4, dialogue detection off). Use `--line-mode-drc-profile` and `--rf-mode-drc-profile` to select the two DRC profiles separately.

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

### One-pass encoding

A pipe uses a fixed −31 dB dialnorm and the `film_light` line and RF DRC profiles by default. Use `--custom-dialnorm` (−31 to −1 dB) and the two DRC switches to override them. Each `-` selects the corresponding process stream. Stdin takes interleaved raw PCM. Stdout carries complete elementary EC-3 access units and diagnostics use stderr. The same explicit metadata settings work with file paths. The example below uses the tone generated above in a POSIX shell or Windows Command Prompt.

```text
jocforge encode-pcm - - --channel-layout 7.1.4 --input-format f32le --sample-rate 48000 --custom-dialnorm -24 --line-mode-drc-profile none --rf-mode-drc-profile none < tone.pcm > live.ec3
```

Python users can use [`Encoder.push()` and `finish()`](python-api.md) to obtain the same kind of complete access units with sample timestamps. The Rust and C examples push 256-frame chunks and drain AUs before requesting more input. The final chunk takes the programme to 8,193 frames. From a repository checkout, run the Rust example or compile the C example against the native shared library.

```sh
cargo run --locked -p jocforge --example encode_speaker_tone -- rust-tone.ec3
cargo build --locked -p jocforge-capi
# Linux, using Cargo's default target directory
cc -std=c11 -Icrates/jocforge-capi/include crates/jocforge-capi/examples/encode_speaker_tone.c -Ltarget/debug -ljocforge_capi -o encode_speaker_tone
LD_LIBRARY_PATH=target/debug ./encode_speaker_tone c-tone.ec3
```

On Windows, use an x64 Visual Studio Developer Command Prompt.

```bat
cl /std:c17 /D_CRT_SECURE_NO_WARNINGS /Icrates\jocforge-capi\include crates\jocforge-capi\examples\encode_speaker_tone.c /link /LIBPATH:target\debug jocforge_capi.dll.lib
set "PATH=%CD%\target\debug;%PATH%"
encode_speaker_tone.exe c-tone.ec3
```

Use a fresh filename for each example. Host callers can query per-epoch latency, PTS, valid samples and leading skip. The C header defines buffer lifetimes, backpressure and error handling. [C header](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h)

### Player integration

1. Select the input speaker layout from the source and choose the output JOC profile separately. Feed each decoded PCM block to the encoder in track order. After a partial push, pull complete AUs and retry the unconsumed frames. The layout table above applies to interleaved and planar input.
2. Give the muxer or playback clock each AU's `pts_samples` in units of 1/48,000 second. Use `skip_samples` and `valid_samples` to locate its valid programme audio. The host keeps its original audio/video clock and uses AU timestamps across startup buffering. On a seek, supply the new sample origin, discard old queued packets and continue with the new epoch.
3. For file playback, remux the raw EC-3 with a stream-copy muxer into a container accepted by the target player. For encoded passthrough, hand each complete AU to the platform's encoded-audio transport. When the device API requires IEC 61937 bursts, that transport supplies the burst headers, pacing and device configuration. The selection and signalling accepted by a player, driver or receiver depend on the actual playback path.

Examples of output selections are `--joc-layout idx3 --data-rate 1024` for a 5.1 reconstruction and `--joc-layout idx4 --total-rate 1664` for the paired profile. A 9.1.6 input can use the latter.

```text
jocforge encode-pcm input.wav output.ec3 --channel-layout 9.1.6 --joc-layout idx4 --total-rate 1664
```

| JOC output | Elementary output and admission |
|---|---|
| idx0, idx3 | Independent E-AC-3. Carrier rates are 384, 448, 576, 640, 768 and 1024 kbps. |
| idx2, idx4 | One independent and one dependent substream per AU. Total rates are 1024, 1088, 1216, 1280, 1408 and 1664 kbps. |
| idx1 (flat7x) | Flat 7.1 paired output. A file destination must end in `.candidate.ec3` inside a fresh, empty directory. For a stream, additionally opt in with `--experimental-flat7x` or Rust's `new_experimental_flat7x`. The C entry uses standard admission. |

Two-pass files default to 15 coded objects. To try a reduced budget, use `--joc-objects 8` or `12`. Each non-LFE input speaker needs an object slot. For example, 7.1.4 needs at least 12 coded objects, and 9.1.6 needs 15. One-pass encoding uses 15.

The binary pipe was exercised on Windows and WSL Ubuntu with both frame-aligned writes and 3,707-byte writes. Each platform returned the same 21 AUs and delivered its first AU before EOF. Closing the consumer produced a nonzero exit with diagnostics on stderr. The C example ran with MSVC and Linux cc.

The render report compares individual speaker signals and equivalent ADM inputs with software decoders. The performance report lists its host, configurations, throughput and latency measurements. A physical receiver needs a playback test on the chosen transport. [Render validation](https://github.com/chyinan/JOCForge/blob/main/docs/implementation/fixed-speaker-pcm-render-validation.md) · [Streaming performance](https://github.com/chyinan/JOCForge/blob/main/docs/implementation/pcm-stream-performance.md)
