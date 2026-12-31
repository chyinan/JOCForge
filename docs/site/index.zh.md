![JOCForge](assets/jocforge-logo.png){ .jocforge-logo }

# JOCForge

将 48 kHz ADM BWF 母版或固定扬声器布局的多声道 PCM 编码为 E-AC-3 JOC 音轨。ADM BWF 路径读取声床音频和动态对象的位置；`encode-pcm` 可读取 WAVE 或交错裸 PCM，使用各声道的固定扬声器位置，支持最高 9.1.6 的输入布局。输入布局和输出 JOC 重建配置可独立选择。

[快速开始](quick-start.md){ .md-button .md-button--primary }
[从 crates.io 安装](crates-io.md){ .md-button }
[Python 接口](python-api.md){ .md-button }
[查看源码](https://github.com/chyinan/JOCForge/tree/main){ .md-button }

可使用 CLI、[Rust API](crates-io.md)、[原生 C PCM 流式接口](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h)，或通过 [Python 接口](python-api.md) 进行进程内 NumPy PCM 编码以及 ADM／PCM 文件编码。

<div class="grid cards" markdown>

-   :material-speaker-multiple: **[布局与对象](layouts.md)**

    选择布局、码率和编码对象数。

-   :material-waveform: **[子流与信令](substreams.md)**

    配置 LFE 归属、块划分及 EMDF 承载位置。

-   :material-file-music: **[输出封装](containers.md)**

    生成 CMAF 分片或将 EC3 封装为 MKA、MP4。

-   :material-tune: **[XML 作业与响度](jobs.md)**

    设置渲染区间、首尾静音、DRC 及响度测量。

</div>
