# 固定扬声器 PCM 实现交接

2026-12-11。原生入口接受 48 kHz 固定扬声器 PCM。离线预扫经固定场景渲染、5.1 OAR、真峰值和 BS.1770-4 得到整节目测量。实时入口使用调用者明确给出的 dialnorm 和 DRC。布局、物理顺序、编码回调和 AU 规则见[实现规范](../../architecture/fixed-speaker-pcm.md)。

## 已测结果

- 空间验证覆盖九种输入布局、五种输出 profile，以及反相、物理顺序置换、LFE 和短尾。18 个额外的 8/12 对象预算组合生成了 36 份实码流，OpenJOC 对象渲染的最差目标声道能量份额为 99.84%。宽声道和高度在 OpenJOC 默认渲染、实验对象渲染和 DRP 中表现不同。逐路增益、时移、SNR 与解析结果见[空间与码流报告](../../implementation/fixed-speaker-pcm-render-validation.md)。
- 在 Windows 的 Ryzen 7 9800X3D 上，9.1.6 → idx3 的 300 秒节目产出 9,376 个 AU，含并发负载的连续供给实测为 2.43 倍实时，进程峰值工作集 28.32 MiB。不同布局、排程、运行负载、首包时间和复测方式见[实时性能报告](../../implementation/pcm-stream-performance.md)。
- 8,193 帧合成六声道 PCM 经实时 CLI 产生 6 个 idx3 AU。MediaInfo 26.05 在两次作业的每个 AU 读到申报的 dialnorm 23 或 29，ID1 均为两个零字节。line/RF 由 film_light/music_standard 切换为 none/none 后，ID2 从 0594C0 变为 059000。相同 PCM 编成 idx1、idx2、idx4 后，OpenJOC 0.21.1 或 MediaInfo 识别了各自的 I0+D0 布局。原始合成输入和这些候选存放在开发机验证目录 `E:/CodexStaging/jocforge-pcm-build/declared-epoch-hyt134ry`。
- 同源 7.1.4 → idx3、1,024 kbps、dialnorm −24、两路 DRC 均为 none 的 C、Rust 与 CLI 输出均为 6 AU、24,576 字节，SHA-256 为 `92e2c655c39126fbb7e94bafa735ddc2a12a97e84e22d34220892c09b5c87e89`。C 平面输入也参与逐字节对照。

## 剩余验证

实体 AVR 试听仍待安排。下轮优先复核双顶中声道在预设与自定义几何中的定位，以及宽声道、高度在 DRP 对象渲染中的输出。重测沿用空间报告的角色时隙、同源 ADM 和显式渲染模式，分别保留解码器的定位与波形数值。实时期限随设备和竞争负载变化，部署到宿主时应实测其回调与排队延迟。
