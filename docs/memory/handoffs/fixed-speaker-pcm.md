# 固定扬声器 PCM 实现交接

2026-12-11。原生入口接受 48 kHz 固定扬声器 PCM。离线预扫经固定场景渲染、5.1 OAR、真峰值和 BS.1770-4 得到整节目测量。实时入口使用调用者明确给出的 dialnorm 和 DRC。布局、物理顺序、编码回调和 AU 规则见[实现规范](../../architecture/fixed-speaker-pcm.md)。

## 已测结果

- [同源 ADM 对照](../../implementation/fixed-speaker-pcm-adm-comparison.md)列出三种布局的输入样本、静态坐标、预扫响度、逐 AU 空间元数据和重建系数差异。
- 空间验证覆盖九种输入布局、五种输出 profile，以及反相、物理顺序置换、LFE 和短尾。18 个额外的 8/12 对象预算组合生成了 36 份实码流，OpenJOC 对象渲染的最差目标声道能量份额为 99.84%。宽声道和高度在 OpenJOC 默认渲染、实验对象渲染和 DRP 中表现不同。逐路增益、时移、SNR 与解析结果见[空间与码流报告](../../implementation/fixed-speaker-pcm-render-validation.md)。
- 在 Windows 的 Ryzen 7 9800X3D 上，9.1.6 → idx3 的 300 秒节目产出 9,376 个 AU，含并发负载的连续供给实测为 2.43 倍实时，进程峰值工作集 28.32 MiB。不同布局、排程、运行负载、首包时间和复测方式见[实时性能报告](../../implementation/pcm-stream-performance.md)。
- 8,193 帧合成六声道 PCM 经实时 CLI 产生 6 个 idx3 AU。MediaInfo 26.05 在两次作业的每个 AU 读到申报的 dialnorm 23 或 29，ID1 均为两个零字节。line/RF 由 film_light/music_standard 切换为 none/none 后，ID2 从 0594C0 变为 059000。相同 PCM 编成 idx1、idx2、idx4 后，OpenJOC 0.21.1 或 MediaInfo 识别了各自的 I0+D0 布局。原始合成输入和这些候选存放在开发机验证目录 `E:/CodexStaging/jocforge-pcm-build/declared-epoch-hyt134ry`。

## 软件集成验证

- 用四种样本格式都可精确表示的 6,171 帧 7.1.4 信号，交叉测试 RIFF、RF64、BW64、raw 和 s16、s24、s32、f32。16 次实际 CLI 编码输出逐字节相同，SHA-256 为 `655b0f756d4a6de367d449f4f22cb2c701bf9b4005a167d1b585cce897ad5a59`。
- 同源 7.1.4 → idx3、1,024 kbps、dialnorm −24、两路 DRC 均为 none 时，Linux gcc C17 SDK 示例以及 Windows C、Rust、CLI 的输出均为 6 AU、24,576 字节，SHA-256 为 `92e2c655c39126fbb7e94bafa735ddc2a12a97e84e22d34220892c09b5c87e89`。Windows C 平面输入也参与逐字节对照。两个独立 C 句柄分别接收不同信号，同时运行与顺序运行时，每路都与各自的结果逐字节相符。
- 在同一台 Windows 主机上，将 9.1.6 PCM24 测试音重复至 60 秒，走离线预扫并输出 idx4、1,664 kbps。两遍编码及文件发布耗时 17.11 秒，进程峰值工作集 31.74 MiB。输出含 1,876 个 I0+D0，合计 12,486,656 字节，3,752 个子流帧的 CRC 余数均为零。输出 SHA-256 为 `d7507597463d5768c4072aa64b3e5855c83d5a309867a1753a1100074efbed41`。内存数值对应此次 60 秒作业。文件发布仍按 AU 保留账本。命令、二进制摘要和 20 毫秒采样记录的统计见开发机 `E:/CodexStaging/fixed-pcm-minute-e20f80bi/measurement.json`。

## 剩余验证

开源版本有已知设备兼容性限制。实测 DRP 的常规 5.1 输出有声，所测宽声道和高度的对象渲染为静音。本轮未连接实体 AVR。下轮用同源 ADM 和相同角色时隙复核双顶中声道在预设与自定义几何中的定位。实时期限随设备和竞争负载变化，部署到宿主时应实测其回调与排队延迟。
