# 固定声道 PCM 空间渲染验证

## 测量方法

每个扬声器独占 12,288 帧。时隙中依次放入对数扫频、单样本脉冲和窄带音，首尾留出静音。普通声道扫频范围为 60 Hz 至 17 kHz，音调为 997 Hz。LFE 扫频范围为 19 Hz 至 115 Hz，音调为 53 Hz。源文件是 48 kHz、24 位 PCM。调换物理轨道后，每个扬声器保持原来的时隙。

比较器在 ±2,048 样本内搜索相关峰，根据各输入时隙选择公共延迟。比较时保留原始增益，并将解码器缺失的首尾补为零。JSON 包含逐路 RMS、峰值、相关系数、SNR、频带增益、音调相位差、各输出能量和实际输出长度。“定位正确”要求目标扬声器在该时隙的能量严格大于其他每一个输出。串音按最强非目标输出相对于目标输出计算。

另列的局部 SNR 以目标扬声器自己的延迟和一个最小二乘增益校正。它反映该路波形在校正后的误差。公共延迟、未校准的误差和增益仍在 JSON 中，可分别检查扬声器间时差和响度。静音的延迟和零能量的相关系数记为 `null`。

## 等价 ADM 对照

独立测试工具按声明的输入角色读取同一份 PCM。它按 7.1.2 生成十个 DirectSpeakers 床槽，在缺少的床轨写零。宽、顶前和顶后使用有坐标的静态 Objects。坐标对应固定场景规定的 P15 扬声器位置。所有源样本以 PCM24 原样重排。一次 5.1.4 测试交换了左右输入轨并更新声明，生成的 ADM 文件与原来逐字节相同。工具只用于构造对照输入。[声道与位置定义](../architecture/fixed-speaker-pcm.md)

2026-12-11 的对照使用 JOCForge CLI 1.2.1。Windows 基线二进制 SHA-256 为 `0ce2a3ade57c710b14a3f6fac775c984f7ebe8a9fa5e4ae73c124d48fe2c19bf`。解码器为带对象位置渲染的本机 OpenJOC 0.21.1，SHA-256 为 `7d4fa49d2a5938d8121461d61f36fefc12db84a9c97068a8b864a641a1167715`。两次渲染读取同一份 EC-3，均使用默认 dialnorm，源 PCM 仅供渲染后测量。

| 输入 | 帧数 | idx3 默认定位 | idx3 对象定位 | idx4 默认定位 | idx4 对象定位 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 5.1.4 | 122,880 | 6/10 | 10/10 | 6/10 | 10/10 |
| 7.1.4 | 147,456 | 8/12 | 12/12 | 8/12 | 12/12 |
| 9.1.6 | 196,608 | 8/16 | 16/16 | 8/16 | 16/16 |

三种布局在两种模式下都保留了测试节目的帧数。默认模式选择 `legacy_carrier_point_presentation`。在 9.1.6 的 idx3 对照中，宽和顶前的标记移到前左、前右，顶中移到侧环绕，顶后移到后环绕。这八个输入在各自目标输出的能量份额均为零。5.1.4 上的顶后移到侧环绕。

同一 9.1.6 源另测了五个 profile。idx0 和 idx3 使用 1,024 kbps，其余使用 1,664 kbps。下表均使用 OpenJOC 对象位置模式，16 个标记都以各自目标输出为主。频带、相位和 SNR 使用的增益与延迟见测量方法。

| Profile | 公共延迟（样本） | 最低目标能量份额 | 最强串音 | 最低局部 SNR |
| --- | ---: | ---: | ---: | ---: |
| idx0 | 279 | 99.80% | −26.95 dB | −5.70 dB |
| idx1 | 288 | >99.99% | −54.33 dB | 26.51 dB |
| idx2 | 288 | 99.48% | −22.86 dB | 26.51 dB |
| idx3 | 279 | 99.80% | −26.98 dB | −5.70 dB |
| idx4 | 288 | 99.48% | −22.86 dB | 26.51 dB |

9.1.6 的 idx4 对照在公共延迟下最低相关系数为 0.9767，保持默认解码电平的最低 SNR 为 2.89 dB。逐路校正后最低相关系数为 0.9989。idx3 的相关峰分布在 276 至 294 个样本，公共延迟下的最低相关系数为 0.3635。这组信号能分别检出定位正确、各路延迟差异和波形误差。

## 复现

在仓库根目录执行以下 PowerShell 命令。Python 环境需要 NumPy、SciPy 和 SoundFile。本次分别使用 2.4.3、1.17.1 和 0.13.1。将两款 CLI 放入 PATH。为成对的 idx4 码流准备一个新的空目录。

```powershell
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$attempt = New-Item -ItemType Directory -Path (Join-Path $work 'encode') -Force
$source = Join-Path $work 'probe.wav'
$adm = Join-Path $work 'control.adm.wav'
$stream = Join-Path $attempt.FullName 'control.candidate.ec3'
python scripts/check_pcm_spatial_render.py generate $source --case channels --layout 9.1.6
python scripts/make_fixed_speaker_adm.py $source $adm --layout 9.1.6
jocforge encode $adm $stream --joc-layout idx4 --total-rate 1664

foreach ($mode in 'default','objects') {
    if ($mode -eq 'objects') { $env:OPENJOC_POINT_PANNING = 'objects' }
    else { Remove-Item Env:OPENJOC_POINT_PANNING -ErrorAction SilentlyContinue }
    $out = Join-Path $work "$mode.caf"
    openjoc render-joc $stream --layout 9.1.6 --output $out --no-progress
    python scripts/check_pcm_spatial_render.py measure $source $out --case channels --layout 9.1.6 --max-delay 2048 --report "$work/$mode.json" --require-routing
}
Remove-Item Env:OPENJOC_POINT_PANNING -ErrorAction SilentlyContinue
```

9.1.6 使用 CAF 保存宽和顶中位置。5.1.4、7.1.4 可使用 WAV。比较器按扬声器名称匹配输入和渲染结果，处理后环绕和侧环绕的顺序差别。自定义输出需要用 `--render-order` 声明每个物理槽。OpenJOC 的 5.1.2 和 7.1.2 预置使用顶前，JOCForge 的两顶输入使用顶中，比较这两种输入时应提供顶中的自定义渲染布局。

默认 9.1.6 对照的 `--require-routing` 返回 1，对象位置对照返回 0。返回值只判定逐时隙定位。可以用 `--case antiphase` 生成反相前左右，用 `silence` 生成全静音，用 `short --short-samples 1` 生成单帧输入。`beq-safe` 和 `beq` 使用相同的低频提升，前者留有余量，后者为超过满量程的浮点输入。

本节记录软件解码器的扬声器输出。实机 AVR 的扬声器定位、监听和响度需要另行测量。
