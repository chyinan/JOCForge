# 模块映射

| 路径 | 职责边界 | 当前实现 |
|---|---|---|
| domain/numeric | 有限浮点、定点坐标与截断 | `FiniteF32`、r32 运算、Q15 坐标及整数转换 |
| domain/state | 读取与准入状态 | `ReaderEofMachine`、`EncodeError` |
| domain/frontend | 选定 XML/DBMD 输入、bed 物理身份和 candidate AXML/CHNA graph/event identity | F01E job/DBMD parser、bed/channel join、candidate real-source physical-host/ATU UID identity、28 单block事件 admission、candidate same-source DBMD parse/join 和 control52 set 已按各自界限验证；SOURCE_BINDING_TO_SELECTED_JOB 未解，未接主 encode；完整 control38、callback state 和 F03/F04 audio wiring 仍 deferred |
| domain/spatial | SourceFlags/CurrentFeatures、spatial_control/spatial_audio boundaries, selected primary installed48 source map/activity, P11 geometry, F04G membership and F04F filter/tail previews | Existing component/LFE/Type10/receiver/mode0 stages now join through `spatial_audio_composer`: g0/g1 stage complete priming roots; g>=2 validates component g、LFE g-2 and reader envelope g/invocation g-2 before one receiver/QMF execution, then returns the canonical F04 after-root and immutable J05 projection. No local commit authority is added. Primary upstream render/matrix/tail joins, all cached drains, short-tail regeneration, application caller and parent transaction remain open. |
| domain/joc/downmix_profile | `JocDownmixProfile` 边界 | 空壳；无常数 |
| domain/joc/huffman | F05Q 码表与位流 | 绑定码表身份，按容量读写 Huffman 位流 |
| domain/joc/emdf | F13 body barrier、ID1 configuration、metadata owner boundary | Same-source ID11/ID2/ID14 proposals and typed ID1 configuration feed a noncommitting `stage_source`; timer and all four queues advance on one clone, source0/1 still execute suppression pops, and source2+ can return EMDF. The leaf returns owned after-state plus specialized receipt and does not retire/install production state. Full meter execution, config[2] typed gating binding, F13C/F12 join, parent install and durable output remain open. |
| domain/joc/synthetic_coordinator (tests only) | F05JL caller-provided receipt validation | `#[cfg(test)]` only; validates six synthetic stage receipts and the final ID14 body; no producer, production API, JOC state delta or root readiness promotion |
| domain/joc/oamd | F05O rowdata wire/body boundaries, F05T selected trim-section codec, and F05L body/queue boundary | F05O rowdata encoder and single unprotected-body reader plus the F05T stateless trim-body codec/minimal DBMD default projection are locally verified direct slices; whole F05O/F05T semantics and F05L body/queue production remain deferred |
| domain/joc/oamd/reader_target | F05R56 marker/history、Type11 wire roundtrip、reader56 和 callback-local target receipt proposal | selected producer locally verified；不得本地 commit，不包含 F05L queue/body、F05JC/J05 或 parent transaction |
| domain/joc/coefficient_payload、coefficient_fitting、dispatch_state、programme_state | F05JC/F05JL fit、retry、sequence、ID14 proposal 与 selected JOC owner root | J05 projection feeds temporal/geometry/180-cell fit and deterministic retry. Exact `JOCSEL01` canonical bytes bind only true JOC-owned persistent state; cold and nonzero structural vectors pass. Sequence advances only after a complete body and uses the explicit same-callback F04D index. Parent install and real-audio validation remain open. |
| domain/meter | 计量规则和 immutable programme measurement receipt | Narrow meter primitives plus the exact receipt value schema and case-sensitive public gating meanings exist. ID1 nine-field projection passes the approved half-dB/gating cases; the whole meter prepass/finalize producer is not connected and fixture receipts cannot grant READY. |
| domain/profile/flat7x_access_unit_target | 1664 kbps Flat7x I0/D0 target plan, metadata validator and CRC-checked byte-sequence candidate | Concatenates caller-provided frame slices in I0→D0 order; syntax parsing, runtime lineage and F15 publication remain separate; `production_allowed=false`. |
| domain/publication/flat7x_au_output | Target-only F15 staging owner, pair-aware AU ledger entry, and typed append receipt candidate | Validates whole-unit length/hash and per-frame CRC fields; GTC and product binding remain open; selected 5.1 `OutputOwner` is unchanged. |
| io/flat7x_au_append | Staging-file adapter for one composed I0+D0 proposal | Checks offset, write totals, sync and exact readback, then returns a receipt candidate; failed staging requires attempt abandonment; no final exposure or 5.1 sink connection. |
| domain/transform | Selected F08 analysis transform stages | Existing F08 stages preserve their dual-bank/history contract. The AC-3 prototype applies the public ETSI long-transform equation with the validated mathematical window provider and returns one block-local spectrum. |
| domain/codec/bitio | bounded MSB-first `FrameBitWriter` and `FrameBitCursor` | Preflights compound field capacity and preserves surrounding bits outside each written range. |
| domain/codec/emdf_skip_field | Flat7x target-scoped D0 block-2 skip-field serializer | Requires a complete nonempty container and writes `skiple=1` + U9 `skipl` + C bytes; C=1..511; missing/oversize input returns before writing. Generic `skiple=0` syntax remains outside this target API. The synthetic D0 assembler places it at the caller layout cursor; native cursor/owner binding remains open. |
| domain/codec/frame_syntax | E-AC-3 字段语法 | 已选 BSI 的 DRC 字段与混音信息绑定 |
| domain/codec/frame_size | 帧大小映射 | `Eac3FrameSize` 按载波码率或帧字节数解析 |
| domain/codec/bap | F12A BAP row allocation | Existing 48 kHz independent-row calculator consumes explicit exponent/allocation controls and a hash-validated public BAP provider; coupling, delta and AHT remain outside this selected helper. |
| domain/codec/mantissa | Selected F12S clipping and quantization | The 5.1 writer keeps its selected F12S path. AC-3 block quantization has an isolated ETSI reconstruction-table mapping and an explicit caller-selected tie policy. |
| domain/codec/frame_builder | Selected D0 BSI composition and Flat7x I0 AC-3 header segment | D0 composition consumes explicit BSI values; the I0 header helper writes syncinfo through optional `compr` and returns before caller-owned BSI tail. Neither helper creates audio. |
| domain/codec/ac3_bsi_tail | Flat7x I0 AC-3 BSI-tail serializer | Writes caller-authored optionals at header end 62/70, omits acmod=0-only fields for target acmod=7, validates field widths and bounded addbsi extent, and returns a tail receipt. |
| domain/codec/d0_frame_assembler | Flat7x dependent D0 six-block frame structure | Copies caller-owned opaque block spans, inserts one block-2 skip-field, generates approved E-AC-3 CRC2 after staging, and checks the frame residual; synthetic only, production disabled. |
| domain/codec/i0_frame_assembler | Flat7x I0 AC-3 structural frame assembly | Keeps the opaque-span API and adds a typed-field entry that serializes BSI privately, then composes six caller audio-block spans, optional auxdata, CRC1/CRC2 and one caller commit; audio production and product admission remain open. |
| domain/codec/ac3_audio_block | AC-3 3/2+LFE block-zero producer prototype | Produces one complete long-transform audblk from explicit PCM windows, exponent plans and bit-allocation controls. Supports independent channels, caller-selected chbwcod 48 / 217 bins, cplinu, delta absence and optional skip data; gainrng code 0 is the supported caller value; `production_allowed=false`. |
| domain/codec/core_layout | 5.1 六 carrier 边界 | 空壳；无 sample mapping |
| domain/codec/substream_topology | 子流布局 | `SubstreamPlan`、块分组、LFE 归属与 EMDF 位置 |
| domain/codec/rate_profile | 1,024 kbps / 6 blocks / 1,536 samples / 4,096 bytes 边界 | 空壳；无 rate plan |
| domain/integrity/crc16 | E-AC-3 CRC16 generation and residual verification | Polynomial `0x8005`, init 0, MSB-first; reused by the keyless F14K owner and additive Flat7x D0 assembler. I0 AC-3 generation uses the codec-specific adapter below. |
| domain/integrity/ac3_crc16 | ETSI-derived AC-3 CRC1/CRC2 generation | Reuses the polynomial/bitwise primitive, derives CRC1 from the suffix, applies the crcrsv collision adjustment and verifies residuals for the production-disabled I0 assembler. |
| domain/integrity/keyless_checksum | 公共 keyless profile 校验、CRC32 和 CRC8 | 仅接受 `keyless-crc32-crc8-crc16.v1`；拒绝其他 profile，不接触认证材料 |
| domain/integrity/programme_owner | F14K 单 owner 状态、SOURCE/DISPATCH/AU stages 和局部提交 | keyless root 局部验证；全局 CallbackTransaction、私有认证和 native receipt 格式仍未实现 |
| domain/timeline | 已批准 callback/source/writer/AU 时钟类型边界 | Typed g/q/s/d/writer/j indices and selected conversion rules are implemented and used by J05/F05/F13 boundaries；不得用裸 `usize` 跨域。 |
| domain/publication | 输出提案与账本 | 追加、完成和发布回执 |
| domain/transaction | 事务标识与 owner 引用 | 回调和源事务、状态可用性投影 |
| application | 输入准备和 owner 协调 | `encode` 接受已准备输入并返回准入计划 |
| io/bw64、pcm | 输入适配 | `bw64` 是保留接口；固定布局 WAVE 的 RF64/BW64 读取位于 `pcm/wave_pcm` |
| io/atomic_output | 原子输出 | 暂存、校验、发布与失败处理 |
| pipeline | 编码协调 | 输入适配、计量、空间回调与输出发布；同时提供 PCM 会话 |
| wasm | 浏览器入口 | 驻留输入与宿主流式输入 |
| capi | 原生 C 入口 | PCM 会话 ABI，见 `include/jocforge_pcm.h` |
| CLI | 进程入口 | `encode`、`encode-pcm`、补全与退出码 |
| validation/eac3_parser | E-AC-3 structural parser | 空壳；validation only |
| validation/ac3_audio_block_parser | AC-3 block-zero structure parser | Validation-only parser checks the supported acmod=7/lfeon=1 branch, exponent syntax, BAP-derived mantissa extent and exact block bit cursor. |
| validation/channel_map_validator | channel-map validator | 空壳；validation only |
| validation/topology_validator | substream topology validator | 空壳；validation only |
| validation/frame_report | frame report | 空壳；validation only |
| validation/w04 | W04 objective/render evidence | 空壳；validation only |

以上职责受已批准 GTC、owner projection、profile 表和 104 行规格映射约束。空模块只物化边界，不授权算法实现。当前无未来 profile 抽象、插件或算法 feature 分支。
