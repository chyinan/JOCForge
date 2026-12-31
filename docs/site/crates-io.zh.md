# 从 crates.io 安装

JOCForge 稳定版发布到 crates.io。编译器需要 Rust 1.85 或更新版本。

## 安装命令行

```sh
cargo install jocforge --locked
jocforge --version
```

包名和可执行文件名都是 `jocforge`。`--locked` 使用包里自带的 lockfile。crate 页面是 [jocforge](https://crates.io/crates/jocforge)。

[快速开始](quick-start.md) 介绍默认 5.1、Flat 7.1 及多声道 PCM 编码。ADM 的 `encode` 命令要求绝对路径；`encode-pcm` 支持相对路径。

## 加到 Rust 工程

在工程目录里执行：

```sh
cargo add jocforge
```

`jocforge` 重新导出了 `encode_request`。`encode_request::run` 写出默认的 5.1 基本流，码率是 1024 kbps：

```rust
use std::path::Path;

fn main() -> Result<(), jocforge::encode_request::EncodeRequestError> {
    jocforge::encode_request::run(
        Path::new("/absolute/input.adm.wav"),
        Path::new("/absolute/output.ec3"),
    )
}
```

此 ADM 便捷接口与 `encode` 的输入要求相同：48 kHz ADM BWF、16 位或 24 位整数 PCM、绝对路径。固定扬声器 PCM 提供独立的 Rust 模块（`pcm_encode`、`pcm_stream`、`pcm_transport`）、[原生 C 流式头文件](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h)和 [PCM 示例](quick-start.zh.md#pcm)。

## Python 包

[Python 接口](python-api.md) 通过原生 wheel 支持 NumPy PCM 流式编码及 ADM／PCM 文件编码，与 Rust crate 分开安装。所需版本在 PyPI 正式发布后，`python -m pip install jocforge` 才能选择该版本。

## 已发布的 crate

命令行和编码 API 依赖 `jocforge`。Cargo 会带上另外四个 crate。验证工具和浏览器包没有发布。

| Crate | 内容 |
|---|---|
| [`jocforge`](https://crates.io/crates/jocforge) | 命令行和 `encode_request` |
| [`jocforge-pipeline`](https://crates.io/crates/jocforge-pipeline) | 编码流水线和打包进去的 provider 资源 |
| [`jocforge-application`](https://crates.io/crates/jocforge-application) | 应用编排 |
| [`jocforge-io`](https://crates.io/crates/jocforge-io) | WAV 和容器读写 |
| [`jocforge-domain`](https://crates.io/crates/jocforge-domain) | 编解码和 provider 实现 |
