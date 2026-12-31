# Python API

如果所需版本已经在 [PyPI](https://pypi.org/project/jocforge/) 发布，可直接安装：

```sh
python -m pip install jocforge
```

也可以用 `python -m pip install <wheel.whl>` 安装下载的对应平台 wheel，或在安装 Rust 和 Python 后从完整源码构建：

```sh
python -m pip wheel ./python --no-deps -w dist
```

将构建好的 wheel 安装到 Python 环境中。源码构建默认使用开发版版本号。支持 Python 3.10 或更新版本；原生 wheel 平台包括 Linux x86-64（manylinux_2_28）、Windows x86-64，以及分别构建的 macOS ARM64 和 Intel。wheel 内置匹配版本的原生编码库和命令行程序，运行时无需再下载程序。NumPy 和 CFFI 由 pip 安装。

## NumPy 和实时 PCM

```python
import numpy as np
import jocforge

block = np.zeros((8193, 12), dtype=np.float32)
data = jocforge.encode_pcm(block, layout="7.1.4", dialnorm=-24)
jocforge.encode_adm("mix.adm.wav", "mix.ec3")
```

`encode_pcm` 直接调用原生 C ABI，不启动子进程。输入为原生字节序的 NumPy float32 数组，形状为（采样帧数，物理声道数），采样率固定 48 kHz，样本必须有限且位于 −1 到 +1。不会自动重采样、转置或测量响度。非连续或带步长的数组通过块级连续副本支持。

输入扬声器布局必须明确选择，不能仅凭声道数区分 7.1 和 5.1.2。支持 5.1、7.1、5.1.2、5.1.4、7.1.2、7.1.4、7.1.6、9.1.4 和 9.1.6。7.1.4 的默认物理顺序为 FL FR FC LFE SL SR BL BR TFL TFR TBL TBR；其他顺序用 `channel_order` 传入角色列表。

`Encoder(layout, *, dialnorm, sample_rate=48000, channel_order=None, joc_layout=3, bitrate_kbps=1024, line_drc="none", rf_drc="none")` 创建流式编码会话。dialnorm 必须在 −31 到 −1，默认输出 idx3、1024 kbps，line/RF DRC 均为 none。输出重建布局与输入扬声器布局是独立选择；具体可用组合由原生 C ABI 校验。实时接口不支持文件模式的自动响度测量和实验性 Flat7x 显式选择。

对较长输入请按有限大小的块提交，而不是将整段节目放在内存中：

```python
with jocforge.Encoder("7.1.4", dialnorm=-24) as enc, open("mix.ec3", "xb") as out:
    for block in my_pcm_blocks:
        for au in enc.push(block):
            out.write(au.data)
    for au in enc.finish():
        out.write(au.data)
    print(enc.latency())
```

- `push(pcm)` 返回当前已完成的 AU 列表；内部按背压情况继续提交未消费的帧。
- 每个 `AccessUnit` 包含拥有独立拷贝的 `data`（完整 AU 字节）、`pts_samples`、`epoch`、`valid_samples` 和 `skip_samples`。按返回顺序写入每个 AU，包括结束阶段的尾帧。
- `finish()` 显式结束并取出尾部 AU，只调用一次。`close()` 释放会话，不自动结束输出。
- `latency()` 返回当前会话的采样计数和时延观测，尚无观测的项目为 None；采样时钟不是墙钟。
- 同一会话的操作由锁串行化；原生错误会关闭会话，重新创建后再编码。`encode_pcm` 一次性返回全部输出字节，仅适用于内存能容纳输入和输出的情况。

九种布局、采样时钟与输出限制见[固定声道 PCM 规范](https://github.com/chyinan/JOCForge/blob/main/docs/architecture/fixed-speaker-pcm.md)。

## 完整文件编码与高级参数

`encode_adm` 和 `encode_pcm_file` 使用 wheel 内匹配版本的原生 CLI，参数逐项传递，无 shell 调用，也不依赖 PATH 中的程序。保留原生文件、覆盖和错误行为，非零退出码抛出 `subprocess.CalledProcessError`。固定声道 PCM 不会恢复原始 ADM 动态对象。

| 设置 | `Encoder` / 数组 `encode_pcm` | `encode_pcm_file` | `encode_adm` |
| --- | --- | --- | --- |
| 输入 | 48 kHz float32 数组 | WAVE 或 raw PCM 文件 | ADM BWF 或 XML 作业 |
| 输入布局和物理顺序 | `layout`、`channel_order` | `channel_layout`、`channel_order` | ADM 自身元数据 |
| 输出重建布局 | `joc_layout` 数字 | `joc_layout` 数字或 CLI 名称 | `joc_layout` 数字或 CLI 名称 |
| 载体 / 总码率 | `bitrate_kbps` | `bitrate_kbps` 或 `total_rate_kbps` | `bitrate_kbps` 或 `total_rate_kbps`（XML 作业另有规则） |
| JOC 对象数 | 原生 C ABI 固定 15 | `joc_objects` | `joc_objects` |
| Surround EX | C ABI 未暴露 | 原生 CLI 行为 | `surround_ex` |
| DRC 和响度 | `line_drc`、`rf_drc`、必填 `dialnorm` | `line_mode_drc_profile`、`rf_mode_drc_profile`、可选 `custom_dialnorm` | XML 作业 |
| 容器与子流信令 | EC-3 AU | EC-3 | `container`、`carriage`、`etsi_strict`、`emdf_profile`、`block_partition`、`dependent_count`、`lfe_owner` |
| 实验性单遍 Flat7x | C ABI 未暴露 | `experimental_flat7x` | 原生文件 Flat7x |
| XML 作业与预检 | 不支持 | 不支持 | `job_xml`、`preflight_only` |

### ADM BWF

未指定参数时沿用原生 CLI 默认值：普通 raw 输出 idx3 / 1024 kbps，CMAF 默认总码率 1664 kbps。载体码率和总码率互斥，各布局及组合由原生 CLI 校验。布局名称为 idx0 到 idx4，flat7x 是 idx1 的别名。

```python
# Raw EC-3, 384 kbps, 12 coded objects (experimental native object budget).
jocforge.encode_adm("mix.adm.wav", "mix.ec3", joc_layout=3,
                    bitrate_kbps=384, joc_objects=12)
# Native Flat7x, aggregate 1664 kbps, Surround EX mode 2.
# Seven-carrier native output requires a new empty attempt directory.
jocforge.encode_adm("mix.adm.wav", "empty-attempt/mix.candidate.ec3",
                    joc_layout="flat7x", total_rate_kbps=1664, surround_ex=2)
# CMAF fragments. D0 is 640 kbps; aggregate 1664 kbps if omitted.
jocforge.encode_adm("mix.adm.wav", "mix.mp4", container="cmaf",
                    joc_layout="idx4", total_rate_kbps=1664,
                    etsi_strict=True, lfe_owner="replace-independent")
# XML jobs expose the native ADM timing/trim/silence, loudness/dialogue,
# dialnorm and DRC, downmix, and other admitted XML controls.
jocforge.encode_adm(job_xml="job.xml", preflight_only=True)
jocforge.encode_adm(job_xml="job.xml")
```

其他 CLI 选项同样有直接对应的关键字参数：`joc_objects`（8、12 或 15）、`surround_ex`（0–2）、`carriage`（skipfld、auxdata、etsi、legacy-ac3）、`emdf_profile`（etsi、strict、deployed）、`etsi_strict`、`block_partition`（6、3+3、2+2+2、1x6）、`dependent_count`（0–6）和 `lfe_owner`（independent、dependent、replace-independent、none）。

XML 作业由 XML 提供输入、输出和载体码率，不要同时传位置路径或显式载体码率。CMAF XML 作业可通过 CLI 对应的容器和总码率选项，XML 载体为 640 kbps。XML 的时间剪辑、静音、响度、DRC、下混等配置详见 [XML 作业](jobs.md)；输出限制详见[子流与信令](substreams.md)和[容器](containers.md)。

### 固定扬声器文件

```python
# Offline automatic loudness measurement; layout may be omitted when
# a WAVE speaker mask identifies it uniquely.
jocforge.encode_pcm_file("7.1.4.wav", "mix.ec3", channel_layout="7.1.4")
# One-pass raw PCM file using explicit input format, clock and physical order.
jocforge.encode_pcm_file("source.f32le", "mix.ec3",
                         input_format="f32le", sample_rate=48000,
                         channel_layout="5.1",
                         channel_order=["FL","FR","FC","LFE","SL","SR"],
                         bitrate_kbps=1024, custom_dialnorm=-24,
                         line_mode_drc_profile="none", rf_mode_drc_profile="none")
```

`input_format` 接受 s16le、s24le、s32le 或 f32le。raw PCM 必须显式指定 `sample_rate=48000` 和 `channel_layout`；WAVE 读取文件头，若有唯一可识别的掩码可省略布局。不指定 `custom_dialnorm` 即保留原生离线自动响度测量。所有输出组合、`joc_objects`、`total_rate_kbps`、`experimental_flat7x` 等参数由原生 CLI 校验。

`encode_pcm_file` 仅接受文件系统路径，内存或实时输入请使用 `Encoder`。

英文完整接口说明与包自带的 [Python README](https://github.com/chyinan/JOCForge/blob/main/python/README.md) 保持一致。
