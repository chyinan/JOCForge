# Install from crates.io

JOCForge 1.2.1 is published on crates.io. You need Rust 1.85 or newer.

## Install the CLI

```sh
cargo install jocforge --locked
jocforge --version
```

The package name and the binary name are both `jocforge`. `--locked` uses the lockfile shipped inside the package. The crate page is [jocforge 1.2.1](https://crates.io/crates/jocforge/1.2.1).

The [quick start](quick-start.md) shows the default 5.1 encode and the Flat 7.1 candidate. JOCForge requires absolute paths.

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

Input rules are the same as the CLI: 48 kHz ADM BWF, 16-bit or 24-bit integer PCM, and absolute paths.

## Published crates

Depend on `jocforge` for the CLI and the encode API. Cargo pulls in the other four crates. The validation tools and the browser package are not published.

| Crate | What it contains |
|---|---|
| [`jocforge`](https://crates.io/crates/jocforge) | CLI and `encode_request` |
| [`jocforge-pipeline`](https://crates.io/crates/jocforge-pipeline) | Encode pipeline and the packaged provider bundles |
| [`jocforge-application`](https://crates.io/crates/jocforge-application) | Application orchestration |
| [`jocforge-io`](https://crates.io/crates/jocforge-io) | WAV and container I/O |
| [`jocforge-domain`](https://crates.io/crates/jocforge-domain) | Codec and provider implementation |
