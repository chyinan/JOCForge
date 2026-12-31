# Install from crates.io

JOCForge stable releases are published on crates.io. You need Rust 1.85 or newer.

## Install the CLI

```sh
cargo install jocforge --locked
jocforge --version
```

The package name and the binary name are both `jocforge`. `--locked` uses the lockfile shipped inside the package. The crate page is [jocforge](https://crates.io/crates/jocforge).

The [quick start](quick-start.md) covers ordinary 5.1, Flat 7.1 and multichannel PCM encoding. The ADM `encode` command requires absolute paths; `encode-pcm` accepts relative paths.

## Add the library

In a Rust project:

```sh
cargo add jocforge
```

The `jocforge` package re-exports `encode_request`. `encode_request::run` writes the default 5.1 elementary stream at 1024 kbps:

```rust
use std::path::Path;

fn main() -> Result<(), jocforge::encode_request::EncodeRequestError> {
    jocforge::encode_request::run(
        Path::new("/absolute/input.adm.wav"),
        Path::new("/absolute/output.ec3"),
    )
}
```

This ADM convenience call uses the same rules as `encode`: 48 kHz ADM BWF, 16-bit or 24-bit integer PCM, and absolute paths. Fixed-speaker PCM has separate Rust modules (`pcm_encode`, `pcm_stream`, `pcm_transport`), a native [C streaming header](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h), and the [PCM examples](quick-start.md#fixed-speaker-pcm).

## Python package

The [Python API](python-api.md) uses native wheels for NumPy PCM streams and ADM/PCM file encoding. It is installed separately from the Rust crates; a version must be published to PyPI before `python -m pip install jocforge` can select it.

## Published crates

Depend on `jocforge` for the CLI and the encode API. Cargo pulls in the other four crates. The validation tools and the browser package are not published.

| Crate | What it contains |
|---|---|
| [`jocforge`](https://crates.io/crates/jocforge) | CLI and `encode_request` |
| [`jocforge-pipeline`](https://crates.io/crates/jocforge-pipeline) | Encode pipeline and the packaged provider bundles |
| [`jocforge-application`](https://crates.io/crates/jocforge-application) | Application orchestration |
| [`jocforge-io`](https://crates.io/crates/jocforge-io) | WAV and container I/O |
| [`jocforge-domain`](https://crates.io/crates/jocforge-domain) | Codec and provider implementation |
