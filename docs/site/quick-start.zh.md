# 快速开始

安装 Rust 和 Cargo 后，安装 CLI：

```sh
cargo install jocforge --locked
```

[从 crates.io 安装](crates-io.md) 还写了 `cargo add jocforge`，以及已经发布的五个 crate。

也可以从本仓库构建：

```sh
git clone https://github.com/chyinan/JOCForge.git
cd JOCForge
cargo install --path crates/jocforge-cli --locked
```

`encode` 命令支持 48 kHz、16 位或 24 位整数 PCM 的 ADM BWF。如果 audioTrackUID 声明了 bitDepth，其值须与 WAV 的实际位深一致。

如果 WAV 保留了未使用的物理轨，CHNA 必须用 `AT_00000000_00` 明确标记这些轨道。编码器只跳过明确标记的轨道，不会根据静音或缺少 CHNA 记录推断轨道未使用。

将 ADM BWF 编码为默认 1024 kbps 的 5.1 音轨。JOCForge 要求绝对路径；`$PWD` 在 PowerShell 和 POSIX shell 中均可用：

```sh
jocforge encode "$PWD/input.adm.wav" "$PWD/output.ec3"
```

装有 OpenJOC 时，检查编码结果：

```sh
openjoc inspect output.ec3 --emdf
```

Flat 7.1 默认 1664 kbps，输出需放入新的空目录并使用 `.candidate.ec3` 后缀：

```sh
mkdir flat7x
jocforge encode "$PWD/input.adm.wav" "$PWD/flat7x/mix.candidate.ec3" --joc-layout flat7x
```

![JOCForge CLI](assets/cli-help.png){ .jocforge-hero }

布局、子流、承载和容器参数写在编码指南里。`jocforge encode --help` 会列出这些参数。

## 固定声道 PCM

先从当前源码构建 CLI。下面的命令读取 48 kHz、7.1.4 声道的 WAVE，使用 5.1 重建布局和 1024 kbps 码率。相对路径从当前目录解析。

```sh
jocforge encode-pcm input.wav output.ec3 --channel-layout 7.1.4 --joc-layout idx3 --data-rate 1024
```

读取无文件头的交错 PCM 时，需要指定采样格式和采样率。下面的示例生成一秒钟的 7.1.4 音频，左前声道播放 480 Hz 方波。请在输出文件名可用的目录中运行。

```sh
python -c "import struct, pathlib; pathlib.Path('tone.pcm').write_bytes(b''.join(struct.pack('<12f', 0.125 if i%100<50 else -0.125, *([0.0]*11)) for i in range(48000)))"
jocforge encode-pcm tone.pcm tone.ec3 --input-format f32le --sample-rate 48000 --channel-layout 7.1.4
```

输入支持 16 位有符号整数、紧凑排列的 24 位整数、32 位有符号整数和 32 位浮点数。raw 对应使用 `s16le`、`s24le`、`s32le` 和 `f32le`。浮点样本须为 −1 到 +1 之间的有限值，含两个端点。

对于 raw PCM，以及无声道掩码或掩码为零的 WAVE，`--channel-layout` 选择下表中的默认顺序。非零 WAVE 掩码按置位的比特从低到高定义轨道顺序。如果文件把后环绕放在侧环绕之前，可以用 `--channel-order FL,FR,FC,LFE,BL,BR,SL,SR,TFL,TFR,TBL,TBR` 指定 7.1.4 的实际顺序。文件同时有非零掩码时，声明必须与掩码逐轨相符。

| 布局 | FL,FR,FC,LFE,SL,SR 之后的默认轨道 |
|---|---|
| 5.1 | 无 |
| 7.1 | BL,BR |
| 5.1.2 | TML,TMR |
| 5.1.4 | TFL,TFR,TBL,TBR |
| 7.1.2 | BL,BR,TML,TMR |
| 7.1.4 | BL,BR,TFL,TFR,TBL,TBR |
| 7.1.6 | BL,BR,TFL,TFR,TML,TMR,TBL,TBR |
| 9.1.4 | BL,BR,WL,WR,TFL,TFR,TBL,TBR |
| 9.1.6 | BL,BR,WL,WR,TFL,TFR,TML,TMR,TBL,TBR |

5.x 布局允许一对完整的后环绕 `BL,BR` 替代侧环绕。前宽声道和中置两侧的声道各有独立位置。若 WAVE 掩码无法表达某个角色，可采用零掩码，再按实际轨序选择默认布局或显式顺序。
