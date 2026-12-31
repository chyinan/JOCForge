# 快速开始

安装 Rust 和 Cargo 后，安装 CLI：

```sh
cargo install jocforge --locked
```

[从 crates.io 安装](crates-io.md) 还写了 `cargo add jocforge`，以及已经发布的五个 crate。

Python 用户可通过 [Python 接口](python-api.md) 直接调用编码器。

也可以从本仓库构建：

```sh
git clone https://github.com/chyinan/JOCForge.git
cd JOCForge
cargo install --path crates/jocforge-cli --locked
```

`encode` 命令支持 48 kHz、16 位或 24 位整数 PCM 的 ADM BWF。如果 audioTrackUID 声明了 bitDepth，其值须与 WAV 的实际位深一致。

DirectSpeakers Bed 可以使用 7.1.2 的扬声器子集，例如单声道 C、立体声、5.0、5.1、7.1 和 5.1.2。编码器按 speakerLabel 映射声道，缺位补静音，保留对象轨。支持 L、R、C、LFE、Ls/Rs（或 Lss/Rss）、Lrs/Rrs、Ltm/Rtm（或 Lts/Rts）。使用小型或多个 Bed 时，每个 Bed 须从零开始、覆盖完整文件、使用唯一的扬声器位置并省略显式增益。同位置声道相加，须预留混音余量并保持对应 DBMD 字段一致。

7.1.4 和 9.1.6 Bed 按固定扬声器位置编码。前顶 Ltf/Rtf 和后顶 Ltr/Rtr 各占一个固定对象，9.1.6 的前宽 Lw/Rw 再占两个。中顶 Ltm/Rtm 保留在内部 7.1.2 Bed。编码时请为这两种布局分别预留 4 个和 6 个对象位置。

如果 WAV 保留了未使用的物理轨，CHNA 必须用 `AT_00000000_00` 明确标记这些轨道。编码器只跳过明确标记的轨道，不会根据静音或缺少 CHNA 记录推断轨道未使用。

将 ADM BWF 编码为默认 1024 kbps 的 5.1 音轨。ADM 的 `encode` 命令要求绝对路径；`$PWD` 在 PowerShell 和 POSIX shell 中均可用：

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

[发布版 CLI](https://github.com/chyinan/JOCForge/releases/latest) 已包含 `encode-pcm`，无需从源码构建。下面的命令读取 48 kHz、7.1.4 声道的 WAVE，使用 5.1 重建布局和 1024 kbps 码率。相对路径从当前目录解析。

```text
jocforge encode-pcm input.wav output.ec3 --channel-layout 7.1.4 --joc-layout idx3 --data-rate 1024
```

读取无文件头的交错 PCM 时，需要指定采样格式和采样率。下面的示例生成一秒钟的 7.1.4 音频，左前声道播放 480 Hz 方波。请在输出文件名可用的目录中运行。

```text
python -c "import struct, pathlib; pathlib.Path('tone.pcm').write_bytes(b''.join(struct.pack('<12f', 0.125 if i%100<50 else -0.125, *([0.0]*11)) for i in range(48000)))"
jocforge encode-pcm tone.pcm tone.ec3 --input-format f32le --sample-rate 48000 --channel-layout 7.1.4
```

输入支持 16 位有符号整数、紧凑排列的 24 位整数、32 位有符号整数和 32 位浮点数。raw 对应使用 `s16le`、`s24le`、`s32le` 和 `f32le`。浮点样本须为 −1 到 +1 之间的有限值，含两个端点。

对于 raw PCM，以及无声道掩码或掩码为零的 WAVE，`--channel-layout` 选择下表中的默认顺序。非零 WAVE 掩码按置位的比特从低到高定义轨道顺序。如果文件把后环绕放在侧环绕之前，可以用 `--channel-order FL,FR,FC,LFE,BL,BR,SL,SR,TFL,TFR,TBL,TBR` 指定 7.1.4 的实际顺序。文件同时有非零掩码时，声明必须与掩码逐轨相符。

只有 WAVE 输入可以省略 `--channel-layout`，前提是非零声道掩码或完整的 `--channel-order` 能唯一确定一种受支持的布局。对于 raw PCM，即使给出了完整的 `--channel-order`，也必须指定 `--channel-layout`。文件编码先按 BS.1770-4 测量节目响度，关闭对白检测。`--line-mode-drc-profile` 和 `--rf-mode-drc-profile` 分别设置线路和射频播放的动态范围控制。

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

### 单遍编码

实时管道默认使用固定的 −31 dB 对白归一化值，线路和射频 DRC 均为 `film_light`。用 `--custom-dialnorm` 可在 −31 至 −1 dB 范围内指定数值，也可分别指定两个 DRC 配置。输入位置的 `-` 从标准输入读取交错 raw PCM，输出位置的 `-` 向标准输出写入完整的 EC-3 访问单元。诊断消息写入标准错误。使用文件路径时也可以指定相同的元数据。下面的命令可以在 POSIX shell 或 Windows 命令提示符中读取前例生成的音频。

```text
jocforge encode-pcm - - --channel-layout 7.1.4 --input-format f32le --sample-rate 48000 --custom-dialnorm -24 --line-mode-drc-profile none --rf-mode-drc-profile none < tone.pcm > live.ec3
```

Python 用户可通过 [`Encoder.push()` 和 `finish()`](python-api.md) 获取完整访问单元及采样时间戳。Rust 和 C 示例每次提交 256 帧，取完可用的访问单元后再读下一块。最后一块把节目总长补足到 8,193 帧。在源码根目录运行 Rust 示例，或构建动态库后编译 C 示例。

```sh
cargo run --locked -p jocforge --example encode_speaker_tone -- rust-tone.ec3
cargo build --locked -p jocforge-capi
# Linux，使用 Cargo 的默认构建目录
cc -std=c11 -Icrates/jocforge-capi/include crates/jocforge-capi/examples/encode_speaker_tone.c -Ltarget/debug -ljocforge_capi -o encode_speaker_tone
LD_LIBRARY_PATH=target/debug ./encode_speaker_tone c-tone.ec3
```

Windows 可在 x64 Visual Studio 开发者命令提示符中编译。

```bat
cl /std:c17 /D_CRT_SECURE_NO_WARNINGS /Icrates\jocforge-capi\include crates\jocforge-capi\examples\encode_speaker_tone.c /link /LIBPATH:target\debug jocforge_capi.dll.lib
set "PATH=%CD%\target\debug;%PATH%"
encode_speaker_tone.exe c-tone.ec3
```

每次运行请使用新的输出文件名。宿主可查询当前编码周期的延迟，以及每个访问单元的时间戳、有效样本数和前导跳过量。C 头文件写明了缓冲区的有效期、背压和错误处理规则。[C 头文件](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h)

### 播放器接入

1. 根据音源选择输入声道布局，单独指定输出 JOC profile。将解码得到的 PCM 按轨序提交。若一次只消费部分帧，先取出完整的访问单元，再提交剩余帧。上表的轨道顺序也适用于平面输入。
2. 把访问单元的 `pts_samples` 交给封装器或播放时钟，时间单位为 1/48,000 秒。用 `skip_samples` 和 `valid_samples` 定位其中的有效节目音频。播放器保留原有音视频时钟，按 AU 的时间戳对齐画面。跳转时传入新的起始样本位置，丢弃旧队列并切换到新的编码周期。
3. 播放文件时，可将裸 EC-3 直接封装到播放器支持的容器。向接收机透传时，把完整 AU 交给平台的编码音频传输接口。若设备 API 要求 IEC 61937 突发帧，由传输层添加帧头、安排发送节奏并配置输出设备。播放器、驱动和接收机各自支持的 profile 与信令以实际播放路径为准。

例如，`--joc-layout idx3 --data-rate 1024` 选择 5.1 重建布局。`--joc-layout idx4 --total-rate 1664` 选择成对子流。下面的命令读取 9.1.6 输入。

```text
jocforge encode-pcm input.wav output.ec3 --channel-layout 9.1.6 --joc-layout idx4 --total-rate 1664
```

| JOC 输出 | 裸码流和准入条件 |
|---|---|
| idx0、idx3 | 独立 E-AC-3 子流。码率为 384、448、576、640、768、1024 kbps。 |
| idx2、idx4 | 每个访问单元含一个独立子流和一个依赖子流。总码率为 1024、1088、1216、1280、1408、1664 kbps。 |
| idx1（flat7x）| Flat 7.1 成对子流。文件名须以 `.candidate.ec3` 结尾，并位于新建的空目录。实时流还须指定 `--experimental-flat7x`，或在 Rust 中调用 `new_experimental_flat7x`。C 入口使用常规准入规则。 |

离线双遍文件默认采用 15 个编码对象，也可用 `--joc-objects 8` 或 `12` 选择较少的对象数。每个非 LFE 输入声道都需要一个对象位置。例如，7.1.4 至少需要 12 个编码对象，9.1.6 需要 15 个。单遍编码使用 15 个。

二进制管道已在 Windows 和 WSL Ubuntu 上验证，分别按完整帧和每次 3,707 字节写入。两端输出的 21 个访问单元逐字节一致，第一包均在输入结束前交付。下游提前关闭后，命令以非零状态退出，并向标准错误写入诊断。C 示例已在 MSVC 和 Linux cc 下编译运行。

空间渲染报告记录了各声道的信号测量、等价 ADM 对照和软件解码结果。性能报告列出测试主机、编码配置、吞吐量和实测延迟。硬件接收机的兼容性需要在所选传输路径上播放验证。[空间渲染验证](https://github.com/chyinan/JOCForge/blob/main/docs/implementation/fixed-speaker-pcm-render-validation.md) · [实时编码性能](https://github.com/chyinan/JOCForge/blob/main/docs/implementation/pcm-stream-performance.md)
