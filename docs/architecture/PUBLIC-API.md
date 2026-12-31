# 公共 API 边界

架构层定义类型和职责；各 direct slice 的具体函数签名以其批准 machine map 为准。

## Profile API

调用者提交含 input、core carrier、carrier codec、JOC algorithm control、payload `downmix_index`、reconstruction layout、topology、rate 和 EMDF carriage 的 immutable `EncodingProfile`。selected 5.1 profile 使用 independent E-AC-3、single-independent topology 和 payload selector 3；Flat7x profile 使用 independent AC-3 I0/BSID6 + dependent E-AC-3 D0/BSID16、pair topology 和 payload selector 1。`joc_payload_downmix_index` 与 `JocReconstructionLayout` 分别保存，即使当前 target 的 wire values 都是 1。CLI 的 `--joc-layout flat7x` 选择 Flat7x route，省略参数保持 5.1 route。`ResolvedEncodingProfile` 同时暴露 carrier codec、topology、payload selector 和 reconstruction layout；CLI 按 carrier codec 路由，profile-aware header writer 从 reconstruction layout 写 `joc_dmx_config_idx`，ID14 coefficient producer 从 payload selector 选择 body channel width。

`FitRepresentationInput.row_layout` 显式标记 FiveChannel 或 SevenChannel coefficient rows。当前 fit producer 提供 FiveChannel；Flat7x payload selector 1 需要 SevenChannel，因此 high-level writer 在输入边界返回 `CoefficientRowLayoutMismatch` 并留出七行 producer seam。七行 coefficient values 继续等待单独的 washed producer contract。

`RenderTarget` 只存在于独立 `ValidationProfile`。Production encode 不接收 `RenderTarget`，render target 的变化不得影响 production profile resolution。

## Architecture-only 1664 target plan

`profile::Flat7xI0D0TargetPlan::approved_contract()` exposes the approved I0=640/D0=1024 Flat7x AU contract as a value-only plan. `profile::validate_flat7x_au_candidate` checks the target metadata and supplied generation labels. `profile::compose_flat7x_au_byte_sequence` then checks the two supplied frame extents and per-frame CRCs and concatenates them in I0→D0 order. The returned value does not parse substream syntax, establish runtime owner lineage, or grant output-owner authority; it is not an `EncodingProfile` and cannot enter the production resolver. `production_allowed` remains false.

`codec::emdf_skip_field::write_flat7x_d0_block2_skipfld` requires a complete nonempty EMDF container and writes `skiple=1`, U9 `skipl=C`, and C bytes at a caller-positioned cursor. Missing or oversize input returns before writing. The Flat7x target requires `1<=C<=511`, one field, block two, and whole-AU fail-closed overflow; generic ETSI `skiple=0` syntax remains outside this target API. The synthetic D0 assembler invokes this helper at its layout-computed span through a caller-owned/unbound insertion offset. Native cursor/owner binding and product admission remain open; `production_allowed=false`.

`codec::i0_frame_assembler::assemble_flat7x_i0_ac3_frame` accepts a validated I0/D0 target, caller-owned BSI/audio bit spans, optional auxdata and an initial `crcrsv` seed. It stages exactly 2560 bytes, generates CRC1/CRC2, checks zero residuals and commits once to the caller writer. The API creates no audio and has no source-generation or product binding; `production_allowed=false`.

`codec::ac3_bsi_tail::write_flat7x_i0_ac3_bsi_tail` serializes the approved caller-authored optionals after the I0 header cursor and returns an exact tail extent. It omits acmod=0-only fields for acmod 7, validates the bounded addbsi U6 length, and remains structural with `production_allowed=false`.

`codec::i0_frame_assembler::assemble_flat7x_i0_ac3_frame_from_fields` takes typed header and BSI values plus six caller-owned audio spans. It preflights the frame writer, stages BSI privately, passes its exact extent to the existing frame assembler, and returns both BSI and frame receipts. The existing opaque-span entry remains available; no audio or production path is added.

`codec::ac3_audio_block::produce_ac3_audio_block` returns one production-disabled AC-3 block-zero candidate for the explicit `acmod=7`, `lfeon=1` bed. Its input carries one previous/current 256-sample window per channel, block flags, DRC/coupling selection, decoder exponent plans, bandwidth/gain codes, BAP controls, delta/skip choices and quantizer policy. The supported row is long transform, independent channels, chbwcod 48 (217 bins), gainrng 0 and seven LFE bins. The result exposes exact bytes/bit length and adapts to the existing I0 opaque-span type; source-generation and publication authority remain outside this block stage.

`publication::Flat7xAuOutputOwner` accepts such a byte-sequence candidate into one whole-AU append proposal, returns a typed pair ledger entry and validates caller-supplied `Flat7xAuAppendReceiptCandidate` fields before exposing an after-owner proposal. This API is target-only: it has no GTC registration or product-plan binding, and the selected 5.1 `OutputOwner` stays on its current path. The separate staging-file adapter is described below.

`jocforge_io::flat7x_au_append::append_flat7x_au_to_staging_file` accepts the proposal and a caller-owned read/write staging `File`. It checks the append offset, writes the aggregate byte sequence, calls `flush` and `sync_all`, reads back the exact appended range, verifies both frame CRCs and returns a receipt candidate. Callers abandon the staging attempt after any error that follows a write; this adapter has no rollback or final-file exposure path.

## Selected job XML values

`frontend::job_configuration::SelectedJobConfiguration::temp_directory()` 只返回 XML 中可选的 `misc/temp_dir` 字段。`SelectedTempDirectoryConfiguration` 保留可选的 `clean_temp` 布尔值和 `path` 字符串；domain 不解析路径、不访问文件系统，也不执行清理。当前 CLI 会在 Meter、callbacks 和编码前拒绝任何已提供的 `temp_dir` 配置。

`SelectedJobFileReferences::output_container()` 和 `SelectedJobConfiguration::output_configuration()` 保留 XML 的 `ec3`、`mp4` 或 `dash` 分支以及可选 format、frame-rate override 和 plugin/base 字符串。它们只描述输入值，不创建 muxer 或 writer。当前 CLI 在解析引用后只允许 `ec3`；`mp4` 和 `dash` 会在解析文件路径前拒绝。

## 时间域 API

公共接口必须使用不同 newtype：

- `AdmSampleIndex`
- `FrontendCallbackIndex`
- `ReceiverCallbackIndex`
- `CodecSourceIndex`
- `JocDispatchIndex`
- `JocWriterIndex`
- `PublishedAuIndex`

这些类型不得互相隐式转换。公共接口不得用裸 `usize` 表达时间域。跨域转换只能由 `CLOCK-MAP.md` 登记的关系生成，并返回带输入域、输出域和规格身份的 immutable receipt。

## Owner API

owner 的公开边界只接收 immutable input、proposal 或 staged result。每次 stage 返回类型化 owner receipt。receipt 至少携带 owner、transaction、before/after generation、canonical identity、changed 和 commit count。Hash 只验证身份，不能代替完整 state。

完整 owner receipt 元数据只用于 committed state owner 和明确登记的 staged owner boundary。纯 numeric 结果、profile 校验和普通时间转换返回轻量 typed value 或 conversion result，不得为了统一框架包装 heavyweight receipt。

## Metadata owner selected source API

`domain::joc::emdf::metadata_bodies::assemble_metadata_bodies` 把同一次 admitted J05/reader receipt 的 ID11、由该 ID11 派生的 ID2 和已成功的 ID14 绑定到同一个 programme/attempt/transaction/source/dispatch。`MetadataOwner::stage_source` 只接受该 lineage-bearing proposal、typed `Id1MeasurementConfiguration` 和 `PublishedAuIndex`；wrapper configuration 由 constructor 固定，不在每个 source 重新传入。返回 `MetadataSourceProposal`，其中含 owned after-state、specialized receipt 和可选 EMDF，但没有安装或 programme-retire 权限。

`MetadataSourceCall`/`process_source` 保留现有 leaf vector API 的本地行为；production parent 不得用它替代 `stage_source`。Measurement receipt gating 只接受 exact `UNGATED`/`DIALOGUE`/`LEVEL`，并在类型内保留 public semantic 0/1/2；selected DI-off ID1 adapter拒绝 DIALOGUE。不得从 `preferred_downmix_mode`、internal enum ordinal、大小写 alias 或裸 numeric fixture 推断 config[2]。只有完整 meter prepass/finalize 才能 mint 该 receipt。时间域使用 typed indices，不接受裸 `usize`。

`frontend::selected_adm_graph::parse_selected_adm_graph(axml, chna)` 是纯输入 API：仅接受调用者传入的 AXML 与 CHNA metadata bytes，返回 candidate 38-track graph/ATU UID identity 和物理 bed join receipt；`admit_object_events(source_samples)` 对此candidate解析单block对象字段与selected时钟域，`build_candidate_object_controls(source_samples, dbmd)` 可消费同源解析的DBMD字段。该candidate API不绑定F01E main job、不在主encode调用图内；不接收path/file handle，不读取WAV data/PCM，也不接管mutable callback state。regular source relation使用`CodecSourceIndex`；物理host和一基CHNA track index使用不同newtype。

production stage 成功返回 `MetadataSourceProposal`，不替换 committed metadata root。EOF 只返回 `MetadataEofProposal`，不生成 source receipt、codec flush 或 durable output。specialized receipt 不是 global `OwnerReceipt<Metadata>`；parent 必须在 F12、integrity 和 durable 条件成功后与其他 owner 一次安装。当前产品入口仍只接 `deployed_compat` selected wrapper；F13C/F12 complexity join、`etsi_emdf` product admission 和全局协调仍 deferred。

application 只协调 receipt。它不得计算 FFT、QMF、BAP、mantissa、Huffman、payload 或 frame。CLI 只负责参数和 I/O 组装。validation 不进入 production 依赖图。

## PostWindow fanout capability

`PostWindowRenderProposal` 表示一次 `INSTALLED48_POST_WINDOW_48X3072` render。Future `spatial_control/F03W` renderer 通过内部构造边界创建它；调用者不能提交 raw audio 或默认值。

`fanout(self)` 只返回 `CurrentFeaturesAudioView` 和 `SpatialAudioPostWindowView`。proposal 与两个 view 都不能 `Clone` 或 `Copy`。两个 view 共享同一个只读 `Arc<[FiniteF32]>`，并保留相同 lineage、显式 `CallbackPhase` 和 payload SHA-256。

CurrentFeatures 接受 `Option<CurrentFeaturesAudioView>`。当至少一个 source 为 READ（`00`）时，必须提供 view；否则以 `ReadAudioMissing` 拒绝。全 RESET/CARRY 时，`None` 合法，CurrentFeatures 不读取音频样本，也不调用 FFT。调用者提供 `Some(view)` 时，即使没有 READ source，CurrentFeatures 仍验证 phase、lineage 和 root identity。正常和 cached-drain 成功路径都接收显式预期 phase，不从音频值推断 phase。

PostWindow fanout 仍生成两个 view。若没有 READ source，父级可以丢弃未消费的 `CurrentFeaturesAudioView`，并保留另一个 view 给 assembler。丢弃 view 不会提交 owner state。未来 spatial-audio assembler 只消费 `SpatialAudioPostWindowView`，再与同 callback 的 matrix、destination 和 LFE inputs 组合。render producer、assembler 和 parent transaction 仍未实现；这些 view 不授予本地 commit 权限。

Direct-LFE scoped stage 是 crate-internal F04C seam。`DirectLfeInputView` 只能从 `spatial_control` 的 opaque ingress authority、validated semantic route 和显式 callback phase 构造；stage 返回线性 ring after-proposal 及可选 Type10 row0 input，不生成 committed receipt，也没有 local commit。

P1.3-E4 的 crate-internal Type10 API 消费同 callback 的 E2 `ComponentStageProposal` 和 E3 `LfeStageProposal`。`spatial_audio_composer` 随后以 admitted reader receipt 验证完整 parent/target lineage：g0/g1 只物化 full-root priming after；g>=2 执行 receiver/mode0 fitting 各一次，并返回 canonical `SpatialAudioAfterProposal` 与 immutable `SelectedJocQmfProjection`。projection 保留实际 QMF/target/final-six buffers、component/LFE origin、reader whole-state hashes和16行 producer generation。任何 hash 都不能代替这些值。composer 没有 commit 权限；parent transaction 仍是唯一安装者。

`JocPayloadInput::from_projection` 只能从该 J05 projection 创建。`stage_selected_joc_source` 校验 fit lineage，使用同次 F04D selected index，所有 representation retry 共用一个 sequence；完整 body 成功后返回 `SelectedJocAfterProposal`，其中含 exact `JOCSEL01` after-root、ID14 body 和 lineage。JOCSEL01不包含 F04 state、F13 queues或 coefficient scratch；proposal 没有 local commit API。

## Reset 与失败

fatal 失败丢弃完整 staged root，并将 programme 标为 `RETIRED`。同一 attempt 不得重试 source。恢复只能从 programme 输入起点执行完整 cold rebuild。未完成 AU、pending payload 或临时文件不得发布。

## Validation API

validation 可以读取最终产物，并调用结构解析、channel-map、topology、frame report 和 W04 检查。validation 不提供 production 参数，也不能被 production crate 依赖。

## F05T selected trim-section API

`domain::joc::oamd::trim_section` 暴露纯函数 `encode_trim_body`、`decode_trim_body`、`parse_dbmd_sections` 和 `selected_trim_from_dbmd_sections`，以及 value-only `Trim`、`EncodedTrimBody` 和 `TrimSectionError`。该 direct slice 只覆盖 Type11 trim body 编解码、DBMD section framing 与 sections 9/10 的 selected default-trim projection；它不解析完整 DBMD 语义、不做非默认 trim 量化、不写入 F05O 外层 section，也不拥有 callback、queue 或 programme state。准确输入/输出与错误边界见 `IMPLEMENTATION-MAP.json` 的 `F05T/trim-section-codec` direct-slice 记录。

## Flat7x coefficient-row serializer seam

Flat7xCoefficientRows validates exactly 15 present objects, one Full point per object, and seven rows per point with the band count selected by each object descriptor. Its write_payload method accepts only the resolved Flat7x carrier/topology/selector profile. The public profile-aware low-level writer also rejects a payload downmix_index that differs from the resolved profile. Full mode codes 0 and 1 are FullCoarse and FullFine in the local ID14 parser; codes 2 and 3 are Sparse.

The current coefficient fitter remains five-channel and is not connected to this seam. A SYNTHETIC/TEST_ONLY fixture serializes one band for 15 objects and the local parser reads selector 1, 15 FullFine descriptors, and 105 coefficient symbols (15 x 7 x 1). The fixture is a serializer/parser shape check, not an audio coefficient producer or candidate.

## Flat7x application source seam

The selected 5.1 path continues through prepare_main_metadata_bodies_for_callback and the existing CoefficientFitProposal / 15x5 fitter. Flat7x uses prepare_main_metadata_bodies_for_callback_with_flat7x_rows, which accepts Flat7xCoefficientRowsProviderOutput containing validated rows. The application binds that output to the accepted SelectedJocQmfProjection through Flat7xCoefficientRowsProposal::from_provider_output. The source after-state advances the fit/geometry source generation to the accepted dispatch while preserving temporal and geometry values; no five-row coefficient fitter is invoked on this branch. The default entry without provider output returns Flat7xCoefficientSourceUnavailable; no production 15x7 provider exists yet.

## Flat7x full-matrix traversal

The serializer consumes each object's point, then its channel rows, then each row's bands. Wash reports the OpenJOC parser uses the same object → point/time slot → channel row → band traversal, with selector 1 selecting seven rows and band_index 0..7 mapping to 1,3,5,7,9,12,15,23. The writer/parser order match is a structural inference; coefficient values and their production rule remain unavailable.

## Native Flat7x output state and publication

Consumers of `OutputOwnerStateReference::canonical_bytes()` should dispatch on
the NUL-terminated prefix. Native Flat7x uses `Flat7xOutputStateV2\0`. The
other paths retain `OutputStateV1\0`. This changes state identities and
receipts that bind them. The encoded I0/D0 bytes retain their existing format.

V2 has these fields in order. Integers are little-endian. Text is a u16 byte
length followed by UTF-8 bytes.

| Field | Encoding |
| --- | --- |
| Profile ID, attempt ID, staging name | Three text values |
| Provider SHA-256 | 32 bytes |
| Generation, next source index, published AU count, length | Four u64 values |
| Ledger entry count | u32 |
| Ordered pair root | 32 bytes |
| Finalized, product name | u8 flag, text |
| Final product SHA-256 | u8 presence flag, then 32 bytes when present |

The initial root is SHA-256 of `Flat7xPairLedgerV1\0`. For each pair in AU
order, hash the previous 32-byte root followed by the canonical entry.
The entry contains AU index (u64), offset (u64), length (u32), aggregate
frame SHA-256 (32 bytes) and CRC residual (u16). V1 embeds the entries
directly. V2 updates the root once per append. The full ledger remains
available through `state_json()` and the typed pair ledger. JSON entries
use `au_index`, `offset`, `length`, `frame_sha256` (lowercase hex) and
`crc_residual`. The typed `Flat7xAuOutputLedgerEntry` additionally retains
source and metadata identities, frame lengths and hashes, F13 and EMDF
evidence, owner generations and both frame CRC residuals. The separate
final ledger digest still covers `OutputDurableLedgerV1\0`, the u32 count
and all entries in order. A V1 state digest cannot stand in for a V2 digest.

During batching, `output-provisional-pair.v1` carries `au_index`, `offset`,
`length` and `durable: false`. The logical owner can advance while the
pair owner reports only the last verified prefix through `durable_length()`.
Use that prefix for persistence decisions. A provisional receipt alone
provides no evidence of a successful write.

The native path commits at 256 pairs or the final partial batch. It checks
the append offset, writes, flushes, syncs and compares the entire readback
before accepting the batch. Failure or cancellation abandons the attempt.
Publication separately checks the full input digest when requested, the
completed ledger and the staged candidate. The candidate is synced and
read back before final exposure.
