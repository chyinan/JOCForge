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

The CLI reads 48 kHz ADM BWF with 16-bit or 24-bit integer PCM. If an audioTrackUID declares bitDepth, it must match the WAV sample width.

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
