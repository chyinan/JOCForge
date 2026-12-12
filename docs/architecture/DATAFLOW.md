# 数据流

```mermaid
flowchart TD
  CLI -->|encode| ADM[encode_request]
  WASM -->|resident / streamed| ADM
  CLI -->|encode-pcm| PCM[pcm_command]
  PCM -->|file| File[pcm_encode]
  PCM -->|pipe / custom dialnorm| Stream[pcm_transport]
  Stream --> Session[PcmEncoderSession]
  CAPI --> Session
```

ADM 路径由 pipeline 准备输入，调用 `jocforge_application::encode` 做 F15 准入并执行返回的计划。PCM 文件路径可做计量预扫；单遍路径通过会话提交和拉取完整 AU。CLI 负责参数与退出码，不在入口实现编解码算法。

## 早期 F01G 候选路径记录

已验证的 F01G candidate 子路径是调用者显式提供 AXML/CHNA metadata payload → `selected_adm_graph` 的 typed physical graph/ATU UID/source-index identity receipt → candidate `adm_object_events` 零起点/单block/样本域 admission → 同candidate raw DBMD payload 经现有parser → physical-host join → candidate control52 set。它不在 CLI `encode` 调用图内，且 SOURCE_BINDING_TO_SELECTED_JOB 仍为 `UNRESOLVED`；F01E job vectors 的 N=6,522,906 与 candidate WAV receipt 的 N=13,888,071 不可合并。它不读取WAV/data/PCM内容，不产生prefix11 geometry、installed48 numeric state 或control38。

批准后的职责流：CLI 收集有界输入 → io 产生输入字节 → frontend 生成不可变语义输入 → application 按 GTC 协调 owner → 各 domain 产生 staged result → publication 产生完整发布提案 → CLI 调用 atomic_output 提交。本轮只物化边界，不启用这条生产路径。

## 1024 kbps Flat7x profile/header slice

本 slice 将 reconstruction layout 作为 immutable attempt configuration 从 profile resolution 传到已有 JOC-header writer：

```mermaid
flowchart LR
  CLI[--joc-layout flat7x] --> P[EncodingProfile: 1024 kbps / 5.1 core / Flat7x]
  P --> R[resolve_selected_profile]
  R --> V[ResolvedEncodingProfile]
  C[CoefficientPayloadInput: downmix_index 3] --> A[Existing 5.1 coefficient path]
  V --> H[profile-aware JOC header writer]
  H --> I[U3 joc_dmx_config_idx = 1]
  I --> O[U6 object-count bits]
  O --> X[U3 extension index]
```

`JocDownmixProfile::SelectedMode0Phase1Index3` remains separate from `JocReconstructionLayout::Flat7x`. The coefficient input continues to use its current 5.1 downmix control, while the resolved layout selects the header's 3-bit index. The selected 5.1 profile follows the legacy writer path. The layout is an immutable profile value, so this slice adds no GTC mutable owner or commit stage. Complete-file output and official-demo structure acceptance remain `NOT_RUN`.

The architecture-only 1664 kbps I0/D0 target plan is not connected to this production flow. Its validator checks supplied source-generation labels and D0 skip-field metadata; the separate byte-sequence candidate accepts caller-provided CRC-checked frame slices and concatenates I0 then D0. It creates neither frame syntax nor an output-owner receipt, durable append or AU publication.

The additive `codec::i0_frame_assembler::assemble_flat7x_i0_ac3_frame` composes the approved AC-3 header with caller-owned BSI-tail and six audio-block spans, carries optional auxdata, and generates CRC1/CRC2 with zero-residual receipts on synthetic bytes. It creates no audio or source-generation join; `production_allowed=false`. The selected 5.1 E-AC-3 path stays unchanged.

`codec::ac3_audio_block::produce_ac3_audio_block` consumes one explicit previous/current PCM window per L/C/R/Ls/Rs/LFE channel, applies the ETSI long transform, consumes caller-selected decoder exponents and allocation controls, and emits one complete block-zero audblk with exact bit extent. The supported row is `acmod=7`, `lfeon=1`, long blocks, caller-selected `cplinu=0`, chbwcod 48 / 217 full-band bins, gainrng 0 and seven LFE bins. Mantissa groups carry across exponent-set boundaries in syntax order, including the final full-band-to-LFE boundary. A validation-only parser confirms field order and exact cursor. The candidate is `production_allowed=false` and remains outside the CLI pair route; six-block assembly, frame-rate fit and same-source receipts are future joins.

`codec::ac3_bsi_tail::write_flat7x_i0_ac3_bsi_tail` serializes the approved caller-authored optionals after the I0 header cursor and returns an exact tail extent. `assemble_flat7x_i0_ac3_frame_from_fields` stages that tail, composes its receipt span with six caller-owned audio spans through the existing assembler and returns BSI/frame receipts. The low-level opaque-span entry stays available; neither entry creates audio or has production authority.

The D0 assembler independently copies its caller-owned BSI/audio spans, inserts one block-2 skip-field at the supplied layout cursor, and generates CRC2 with the E-AC-3 rule. It has no runtime source join or durable publication connection.

The additive `Flat7xAuOutputOwner` stages a complete byte-sequence candidate as one F15 proposal and keeps I0/D0 frame hashes and CRC residuals in one AU ledger entry. The separate IO adapter writes the proposal at the expected staging offset, syncs the file, reads the range back and produces a receipt candidate with the observed write totals and pair CRCs. A failed write may leave bytes in staging; the caller abandons that staging attempt. The adapter does not rename or expose a final file, register a GTC root or alter the selected 5.1 output path.

已物化的 PostWindow fanout capability 位于 F03W `W3072` installed48 输出之后。future renderer 创建一个线性 proposal；`fanout(self)` 生成 CurrentFeatures 和 spatial-audio 两个非 Clone view，并共享同一 immutable `Arc` payload。CurrentFeatures 接收显式 phase。renderer、F04 assembler 和 parent transaction 仍 deferred。

F04C 的 E2 component stage 和 E3 Direct-LFE ring stage 分别消费同代受限输入，并返回不可提交的 proposal。E3 在 `g>=2` 提供 provenance 为 `g-2` 的 Type10 row0。rows1..15 来自当前 callback 的 E2 component15。E4 将两个 proposal 组装为只读的 16×1536 packet。

`spatial_audio_composer` 现消费 E4 proposal 和 admitted `ReaderTargetUpdateReceipt`。它在执行 receiver 前验证 programme/attempt/transaction、完整 F04 before root、phase、component origin g、LFE origin g-2、target envelope g、reader invocation g-2 及每行 producer generation。g0/g1 只安装 component/LFE after 值并产生完整 F04 root g+1；g>=2 才各执行一次 receiver 和 mode0 fitting，得到 final-six、target/carrier QMF、实际 target words 和 J05 lineage。完整 after root 仍只是 `SpatialAudioAfterProposal`，只能由 parent transaction 安装。

F05R56 输入从 `spatial_control` 同代 committed-before root 和 callback inputs 开始。每个 callback 都预览 marker/history 与 target snapshot；`g=0,1` 只返回状态 proposal，不生成 reader invocation 或 receipt。`g>=2` 使用 `q=g-2`，同一次 Type11 encode→wire decode 产生 ID11 body、16 条 previous-aware reader56 records 与 16×6 finite target rows。reader records、targets 和 ID11 必须来自同一预览；target payload 不从 expected literals 或旧 receipt 取值。pending receipt admission 后，F04C 直接消费其实际 target words/逐行 generation，F13 body barrier 原样消费同一 ID11 bytes；两个消费者都不得重跑 reader。

F05RT.6 的默认 MAIN 活动点行按 `JOC51-DEFAULT-AUTO-POSITION-GAIN-V1` 对七个非 LFE 槽逐一乘同一位置幅度，然后作同侧线性折叠。`JOC51-AUTO-POSITION-RATE-SCOPE-V2` 仅将原生 I0 的码率范围扩为 **384、448、576、640、768、1024 kbps**。六档均要求已解析的 48 kHz ADM、5.1/idx3、默认 15 对象、双 auto、六块单独立 E-AC-3、I0 LFE 和块内 skip 字段、部署兼容信令。384 仍输出本地 15 对象；1024 仍只施加一次。

CLI 文件、XML 和公共文件导出共用 `run_inner`。原生自定义选项与预设按同一有效作业判定；源作业 profile 必须与实际原生输出 profile 一致。显式结构组合即使是零依赖、六块、独立 LFE 也没有原生路由身份。文件后缀不参与判定；无损再封装只复制已编码样本。MAIN/Meter 在进入共享 reader 前区分，手动 trim 保留折后顺序。

J05 projection 进入 F05JL 值级链后，依次推进 temporal、geometry 和 180-cell fit。full/sparse/channel 只在本 callback 内作为 retry 输入，不成为 persistent coefficient seed。所有 retry 共用同一个 sequence 与同次 F04D selected index；完整 ID14 成功后才提出 next dispatch/sequence/writer state，失败不推进。temporal、geometry、fit-generation 和 dispatch state 仍等待 programme parent 的一次安装。

F13 先用 `MetadataBodiesProposal` 校验 ID11/ID2/ID14 与同一 J05 source lineage；ID2 必须读取同代完整 ID11 header。`ProgrammeMeasurementReceipt` 只接受 case-sensitive `UNGATED`、`DIALOGUE`、`LEVEL`，对应 public semantic 0/1/2；ID1 config[2] 仅在 DIALOGUE 时为1。selected DI-off 只准入 UNGATED/LEVEL，不能用 false 掩盖 DIALOGUE receipt，也不能使用 internal enum顺序、job downmix字符串或裸数字。`MetadataOwner::stage_source` 使用 constructor-pinned wrapper，在 owned clone 内推进六 timer、生成 ID1，并按 ID11→ID1→ID2→ID14 push/pop，随后按 ID11→ID14→ID2→ID1 生成 source2+ EMDF。返回值保留 owned replacement owner、specialized receipt 和 bodies lineage；parent source transaction 在 F12/integrity/durable 条件全部成功后才可安装。

## Main 时钟

| 域 | 范围或关系 | 行为 |
|---|---|---|
| normal callback | `g=0..4246` | 读取真实输入；最后一次含 1,050 个真实样本和 486 个正零 padding。 |
| cached drain | `g=4247..4250` | 4 次 cached drain；复用末次完整 padded host38 和 control snapshot。 |
| codec source | `s=g-2`，仅 `g>=2` | 共 4,249 个 source，`s=0..4248`。 |
| suppressed source | `s=0,1` | 完整推进所有 selected owner，但不发布 AU。 |
| published AU | `j=s-2`，仅 `s>=2` | 共 4,247 个 AU，`j=0..4246`。 |
| JOC dispatch | `d=g-1=s+1` | source 域有效时建立 dispatch。 |
| JOC writer | `writer=d-1=s` | 当前 source 生成 writer `s`。 |
| F05R56 reader | `q=g-2`，仅 `g>=2` | reader invocation 独立于 callback clock；`g=0,1` 推进 marker/history/snapshot 但无 reader 调用或 receipt。 |
| F05R56 row provenance | direct row0 uses `g`; regular rows use delivered history generation | 16 行 provenance 与 receipt payload 一起传递；相同字节不合并 generation。 |
| publication pop | source `s` pop writer `s-1` | FIFO 延迟一个 source。 |
| AU payload join | AU `j` 消费 ordinary writer `j` 和 JOC writer `j+1` | 两类 writer 域不得混用。 |

EOF 不新增 codec flush。ordinary pending writer `4247` 和 `4248` 丢弃。ID14 pending writer `4248` 丢弃。最终长度为 `4,247 × 4,096 = 17,395,712` bytes。

`g`、`q`、`s`、`d`、writer 和 `j` 必须分别使用 `FrontendCallbackIndex`、`ReaderInvocationIndex`、`CodecSourceIndex`、`JocDispatchIndex`、`JocWriterIndex` 和 `PublishedAuIndex`。公共接口不得使用裸 `usize` 传递时间域。

## Additive flat7x AU plan (contract only)

The approved 7.1 profile contract is not a current executable production path; `production_allowed=false`. It preserves the existing 5.1 row and does not define the D0 audio algorithm or input-specific GTC role map.

```mermaid
flowchart LR
  S[Same-generation source-role plan] --> I0[I0 frame receipt]
  S --> D0[D0 frame receipt]
  I0 --> A[Ordered AU plan: I0 then D0]
  D0 --> A
  A --> M[Complete EMDF in D0 block 2]
  M --> G[Integrity receipt]
  G --> P[F15 atomic publication]
  I0 -. missing .-> R[Reject whole AU]
  D0 -. missing .-> R
  M -. missing or over 511 bytes .-> R
  G -. missing .-> R
```

The plan requires one I0 and one D0 frame for the same source generation. EMDF is one complete skipfld container with a 511-byte maximum; cross-skipfld fragmentation is forbidden. Missing/oversize metadata or any missing frame, role, or integrity receipt rejects the whole AU before publication. All-AU fit, runtime output, GTC source-role projection, and native D0 audio remain `NOT_RUN`/`UNBOUND`; no I0-only partial AU is published.

The target-only `domain/codec/emdf_skip_field` helper writes the ETSI audio-block field at a caller-positioned cursor after delta-bit allocation and before mantissas. It requires a complete nonempty container and emits `skiple=1`, U9 `skipl=C`, and exactly `C` bytes. Missing or oversize target input rejects before writing; overflow never continues into another field. Generic ETSI `skiple=0` syntax is outside this required-container Flat7x API. The helper has no frame-builder callsite, native block-cursor binding, or production admission; `production_allowed=false` remains in force.

独立 validation 读取最终发布结果，调用外部工具解码或比较，输出带工具身份的证据。它不能反馈生产算法常数，不能作为编码器主体。FFmpeg 不属于 production 依赖图。

A separate Wash transaction-boundary supplement binds a per-block JOC call order and distinct in-memory/file-writer paths. It does not identify those calls as I0/D0 or join the per-unit buffer to `fwrite`; it therefore does not validate the I0→D0 AU order or atomicity contract above. Stream role, source generation, commit and failure behavior remain `UNBOUND/NOT_RUN`.
