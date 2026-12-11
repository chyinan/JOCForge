# 同源 ADM 与固定扬声器 PCM 对照

2026 年 12 月 11 日，JOCForge 的两个文件入口读取同一组合成信号。按扬声器角色比较，三个布局共 6,144,000 个源样本逐位相同，14 个静态对象事件的控制坐标也逐位相同。两条路径生成的 OAMD 位置和部分 JOC 重建系数有差异。六组编码共比较 608 对同序号 AU，完整字节相同的数量为零。

## 输入、控制与响度

输入是 48 kHz PCM24。每个角色占用 12,288 帧，依次播放扫频、脉冲和窄带音。ADM 生成器按角色复制源样本，建立十轨 DirectSpeakers 床，把宽、顶前和顶后写成静态对象。两种输入均用 15 个 coded objects、自动 trim、BS.1770-4、关闭对白识别和两路 `film_light` DRC。编码器为同一份 Windows CLI，SHA-256 为 `2615a4b5f2160549dec3a3d1919e097e5caeefa0559f506f369200fb528e10c7`。[合成信号与 ADM 生成方法](fixed-speaker-pcm-render-validation.md)

| 布局 | 节目帧 | 匹配的声道样本 | ADM 空床槽中的零样本 | 坐标逐位相同的静态对象 | 固定 PCM / ADM 响度（LUFS） | 两路 dialnorm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 5.1.4 | 122,880 | 1,228,800 | 491,520 | 4/4 | −18.764107 / −18.769753 | −19 |
| 7.1.4 | 147,456 | 1,769,472 | 294,912 | 4/4 | −18.500916 / −18.506563 | −19 |
| 9.1.6 | 196,608 | 3,145,728 | 0 | 6/6 | −18.329437 / −18.366114 | −18 |

验证器读取 ADM 的 AXML、CHNA 和实际 PCM 回调行，按 bed ID、独立 LFE 或静态对象坐标匹配固定场景的物理槽。每个静态事件都从样本 0 覆盖到节目结束。将事件送入 ADM 的 `build_selected_object_control52`，取输出 XYZ 的三个 f32 位型，与固定场景逐轴比较。两个入口的离线预扫实测真峰值全部为 −6.017152 dBTP。

以 9.1.6 为例，固定 PCM 的宽左、宽右在物理槽 8、9，对应 ADM 行 10、11。顶中左、顶中右在固定 PCM 的槽 12、13，对应 ADM 行 8、9。LFE 在两边均为槽 3。上述编号从 0 开始。样本比较覆盖每个输入回调的全部有效帧。

## 码流和时钟

idx3 使用 1,024 kbps，idx4 使用 1,664 kbps。OpenJOC 0.21.1 分出完整 AU，并按共同的 48 kHz 时钟比较。表中的“系数”指 payload 14 各对象、时间点、carrier 和频带的反量化数值。六组的系数矩阵形状均一致。扬声器输出的位置与波形另有同源渲染实测。[扬声器渲染结果](fixed-speaker-pcm-render-validation.md)

| 布局 | Profile | AU 数（固定 PCM / ADM） | ID14 正文相同的 AU | 不同系数 / 总数 | 最大系数绝对差 |
| --- | --- | ---: | ---: | ---: | ---: |
| 5.1.4 | idx3 | 81 / 80 | 16 / 80 | 1,158 / 72,000 | 6.306152 |
| 5.1.4 | idx4 | 81 / 80 | 48 / 80 | 874 / 100,800 | 9.609375 |
| 7.1.4 | idx3 | 97 / 96 | 16 / 96 | 1,697 / 86,400 | 7.307129 |
| 7.1.4 | idx4 | 97 / 96 | 48 / 96 | 1,377 / 120,960 | 9.609375 |
| 9.1.6 | idx3 | 129 / 128 | 16 / 128 | 2,790 / 115,200 | 8.308105 |
| 9.1.6 | idx4 | 129 / 128 | 48 / 128 | 2,500 / 161,280 | 9.609375 |

608 对共同 AU 的 JOC header 均相同，ID11 正文均有差异。每个 AU 的 OAMD 对 15 个动态槽各给出一次位置更新。按槽序比较活动槽的标准精度 XYZ，608 对都存在位置差。将坐标排序并保留重复次数后，608 对仍有差异。idx3 携带 JOC 的 EMDF 容器中，ID1 和 ID2 各有 304 对正文逐字节一致。

三个节目都恰好填满整数个 1,536 帧输入块。固定 PCM 按 256 帧核心编码延迟增加一个尾 AU。两边正常回调数依次相同，分别为 80、96 和 128。以 9.1.6 为例，固定 PCM 总计 133 次回调、131 个 codec source，ADM 为 132 次回调、130 个 codec source。上表取共同 AU 计算差异，末尾多出的 AU 单独计数。

## 复现

在 JOCForge 根目录按[空间报告](fixed-speaker-pcm-render-validation.md)生成分时 PCM 与等价 ADM。固定 PCM 使用 `encode-pcm`。ADM 使用 `encode --job-xml`，XML 的 metering mode 为 `1770-4`，dialogue intelligence 为 `false`，两路 DRC 为 `film_light`，speech threshold 为 15。为每个输出选择对应的 `--joc-layout`。idx4 的 ADM XML 使用 1,024 kbps 的 dependent 码率。

[独立比较器](../../scripts/fixed_speaker_adm_comparison.rs)的 `rows` 子命令读取两份源文件和该次 ADM 作业的 XML，输出逐角色行号、输入时钟和两次预扫结果。`stream` 子命令读两份实际 EC-3，输出逐 AU 正文、位置和系数统计。以下 PowerShell 示例使用 JOCForge 和 OpenJOC 的本地源码构建比较器，`$decoder` 指向 OpenJOC 根目录。

```powershell
$encoder = (Get-Location).Path
$decoder = (Resolve-Path ../OpenJOC).Path
$tool = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
cargo new --bin --name fixed-speaker-comparison $tool
Copy-Item Cargo.lock "$tool/Cargo.lock"
Copy-Item scripts/fixed_speaker_adm_comparison.rs "$tool/src/main.rs" -Force
foreach ($name in 'jocforge-domain','jocforge-io','jocforge-pipeline','openjoc-eac3','openjoc-joc','openjoc-oamd') {
    $repo = if ($name.StartsWith('jocforge')) { $encoder } else { $decoder }
    Add-Content "$tool/Cargo.toml" "$name = { path = '$repo/crates/$name' }"
}
cargo run --manifest-path "$tool/Cargo.toml" -- rows 9.1.6 probe.wav control.adm.wav adm-job.xml
cargo run --manifest-path "$tool/Cargo.toml" -- stream fixed.ec3 adm.candidate.ec3
```
