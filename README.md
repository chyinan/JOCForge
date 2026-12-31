<p align="center">
  <img src="docs/assets/jocforge-logo.png" alt="JOCForge" width="360">
</p>

<h1 align="center">JOCForge</h1>

<p align="center">
  <strong>The open, independent E-AC-3 JOC encoder.</strong><br>
  ADM BWF or multichannel PCM in. 5.1 and 7.1 E-AC-3 JOC out. Pure Rust.
</p>

<p align="center">
  <a href="https://github.com/chyinan/JOCForge/actions/workflows/ci.yml"><img src="https://github.com/chyinan/JOCForge/actions/workflows/ci.yml/badge.svg?branch=main" alt="Rust CI"></a>
  <a href="https://chyinan.github.io/JOCForge/"><img src="https://github.com/chyinan/JOCForge/actions/workflows/docs.yml/badge.svg?branch=main" alt="Documentation"></a>
  <a href="https://github.com/chyinan/JOCForge/releases/latest"><img src="https://img.shields.io/github/v/release/chyinan/JOCForge?display_name=tag" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License"></a>
</p>

JOCForge is a clean-room Rust encoder for E-AC-3 JOC, the object-audio format used for Dolby Atmos delivery. It accepts two kinds of 48 kHz input:

- **ADM BWF** (`encode`): reads the bed channels, object audio, and moving object positions from an ADM master.
- **Fixed-speaker multichannel PCM** (`encode-pcm`): reads WAVE or interleaved raw PCM in supported speaker layouts up to 9.1.6. It uses the declared speaker positions and does not recover original moving objects from a rendered mix.

The encoder writes the AC-3/E-AC-3 audio carriers, JOC/OAMD metadata and EMDF signalling, and assembles the finished access units. Encoding does not require FFmpeg, a proprietary SDK, or a closed-source encoder.

Most workflows treat the JOC layer as a black box. JOCForge implements it directly: the same binary can produce a 5.1 EC-3 stream, a Flat 7.1 stream, or a CMAF track, with direct control over the object metadata and bitstream signalling.

**[Documentation](https://chyinan.github.io/JOCForge/)** · **[简体中文](https://chyinan.github.io/JOCForge/zh/)** · **[Releases](https://github.com/chyinan/JOCForge/releases/latest)**

## Why JOCForge

- **Independent from the ground up.** A clean-room implementation built from the specification — not a wrapper, a patched codec, or a call into a proprietary binary.
- **The whole encode chain, one tool.** ADM parsing and object rendering, fixed-speaker PCM routing, AC-3/E-AC-3 coding, JOC/OAMD, EMDF and frame assembly all live in the same Rust workspace.
- **Object audio with real motion.** 15 coded objects by default, 32 ms position updates, jump and interpolation metadata, plus experimental 8/12-object modes.
- **Bitstream control most tools hide.** Dependent substreams, four LFE ownership modes, four block partitions, three carriage modes (audio-block skip field, frame-tail auxdata, legacy AC-3 core), and strict ETSI or deployed-compatible signalling.
- **Delivery-ready output.** Raw EC-3, fragmented MP4/CMAF, and MKA/M4A through FFmpeg stream copy.
- **Mastering workflow.** XML jobs, partial renders, lead/tail silence, DRC, downmix, surround/height trims, and BS.1770 loudness metering with a reusable cache.
- **Cross-platform.** Prebuilt Windows, Linux and macOS binaries, or install the CLI from source.

## Pipeline

```mermaid
flowchart LR
    A[ADM BWF] --> B[Object render]
    B --> C[AC-3 / E-AC-3 coding]
    P[Multichannel PCM] --> R[Fixed-speaker routing]
    R --> C
    C --> D[JOC / OAMD + EMDF]
    D --> E[EC-3 access units]
    E --> F[Raw EC-3]
    E --> G[Fragmented MP4 / CMAF]
    E --> H[MKA / M4A via stream copy]
```

## Profiles

| Profile | Reconstruction carriers | Phase signalling | Bitrates |
|---|---|---:|---|
| `idx0` | 5.X | Off | 384, 448, 576, 640, 768, 1024 kbps |
| `idx1` (`flat7x`) | Flat 7.1 | Off | 1024, 1088, 1216, 1280, 1408, 1664 kbps |
| `idx2` | 5.X+2 top-front | Off | 1024, 1088, 1216, 1280, 1408, 1664 kbps |
| `idx3` (default) | 5.X | On | 384, 448, 576, 640, 768, 1024 kbps |
| `idx4` | 5.X+2 top-front | On | 1024, 1088, 1216, 1280, 1408, 1664 kbps |

Five-carrier profiles use `--data-rate`; seven-carrier profiles use `--total-rate`. CMAF additionally accepts a 1536 kbps total.

## Quick start

Install the CLI from crates.io, or download a prebuilt binary from [Releases](https://github.com/chyinan/JOCForge/releases/latest):

```sh
cargo install jocforge --locked
```

Rust projects can depend on the same package. It re-exports the encode pipeline, including `jocforge::encode_request`, `pcm_encode`, and `pcm_stream`:

```sh
cargo add jocforge
```

Python projects can use the [Python API](python/README.md), which exposes 48 kHz NumPy PCM streaming (including AU timing) and ADM BWF / PCM file encoding, including advanced output options and XML jobs. Use a published PyPI version when available or a matching project wheel; the package includes its native encoder.

To build this repository instead:

```sh
git clone https://github.com/chyinan/JOCForge.git
cd JOCForge
cargo install --path crates/jocforge-cli --locked
```

### Encode an ADM BWF master

The defaults are 5.1, 1024 kbps and 15 coded objects. `encode` takes absolute paths; `$PWD` works in PowerShell and POSIX shells:

```sh
jocforge encode "$PWD/input.adm.wav" "$PWD/output.ec3"
```

Flat 7.1 defaults to 1664 kbps; the raw output uses the required `.candidate.ec3` suffix in a fresh empty directory:

```sh
mkdir flat7x
jocforge encode "$PWD/input.adm.wav" "$PWD/flat7x/mix.candidate.ec3" --joc-layout flat7x
```

Write a fragmented MP4 (CMAF):

```sh
jocforge encode "$PWD/input.adm.wav" "$PWD/output.mp4" --joc-layout idx4 --container cmaf
```

Run `jocforge encode --help` for bitrate, substream, carriage and container controls.

### Encode a multichannel PCM mix

The [release CLI](https://github.com/chyinan/JOCForge/releases/latest) includes `encode-pcm`; building from source is optional. This example takes a 48 kHz 7.1.4 WAVE mix and writes EC-3 with the 5.1 reconstruction profile. The input speaker layout and output JOC profile are selected independently:

```sh
jocforge encode-pcm input.wav output.ec3 --channel-layout 7.1.4 --joc-layout idx3 --data-rate 1024
```

For raw PCM, also specify `--input-format`, `--sample-rate 48000`, and `--channel-layout`; use `--channel-order` if the physical slots differ from the named layout's default order. The quick start has raw PCM examples and the slot order for all nine supported input layouts. [English](docs/site/quick-start.md#fixed-speaker-pcm) · [简体中文](docs/site/quick-start.zh.md#固定声道-pcm)

The streaming APIs report access-unit timestamps and presentation trims for player integration. [Python API](python/README.md) · [C header](crates/jocforge-capi/include/jocforge_pcm.h) · [Rust example](crates/jocforge-cli/examples/encode_speaker_tone.rs) · [C example](crates/jocforge-capi/examples/encode_speaker_tone.c) · [Render validation](docs/implementation/fixed-speaker-pcm-render-validation.md) · [Streaming performance](docs/implementation/pcm-stream-performance.md)

## Verified end to end

- Full-length 5.1 encodes verified at all six bitrates (384–1024 kbps), with reference-encoder A/B measurements.
- A 4:29 Flat 7.1 programme at 1664 kbps produced 8,417 access units; OpenJOC admitted the stream in compatibility mode and completed a 7.1 render.
- The resulting MKA opened in Adobe Audition and Windows Media Player; the M4A opened in the iOS system decoder.
- CI runs formatting, workspace checks, Clippy and focused regression tests on Linux and Windows.

## Documentation

[Layouts and objects](docs/site/layouts.md) · [Substreams and signalling](docs/site/substreams.md) · [CMAF, MKA and MP4](docs/site/containers.md) · [XML jobs and loudness](docs/site/jobs.md) · [Python API](python/README.md) · [Development and verification](docs/site/development.md)

## Status

Native 5.1 JOC is the most validated path. The reduced 8/12-object modes remain experimental. Playback compatibility depends on the decoder.

**iOS system decoder (5.1 E-AC-3 JOC):** In testing, the native iOS decoder played the open-source JOCForge output silently. This is an HMAC (keyed authentication) check in the iOS playback path: the open-source encoder does not include the signing key, so it does not produce the authentication data that the tested decoder expects. This is an iOS-specific playback limitation, not an indication that the stream is malformed or incompatible with other decoders. See [Layouts and objects](docs/site/layouts.md) for the tested playback paths. In the separately tested Dolby DRP path, unsigned Flat 7.1 fell back to ordinary E-AC-3 rather than indicating Atmos.

Contributions are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md) for the workflow.

[Apache License 2.0](LICENSE) · [Security policy](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md)
