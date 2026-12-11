# 依赖规则

Selected input preparation uses the existing locked `sha2` 0.10.9 dependency in application to identify caller-provided immutable resource bytes. This LOCAL_TRANSLATION follows SELECTED-INPUT-APPLICATION-REFERENCES-V1 and FRONTEND-COLD-ENTRY-CLARIFICATION-V1. The input adapter remains responsible for validating RIFF and deriving descriptor/sample extent from the same resource. Application coordinates the existing job/profile and ADM event structural admission before retaining the graph, admitted events and immutable Arc snapshot. It performs no file I/O, grants no READY authority, and does not depend on io or validation. A later mutable path must not replace this resource between metering and main.

The PCM I/O crate also uses the locked `sha2` dependency to bind a borrowed parsed RIFF source to its meter read cursor. The cursor retains only the digest and sample position; it does not copy the source byte slice into persistent state.

The atomic output adapter uses the locked `serde_json` dependency to serialize the F15 finalize-intent value into the contract's canonical compact JSON bytes before durable staging. This serialization stays inside `jocforge-io`; domain and application exchange typed proposals and receipts, not JSON values.

Windows output finalization uses the exactly pinned, Windows-only `windows-sys` 0.61.2 dependency in `jocforge-io/src/atomic_output/windows_rename.rs`. After validation and fsync through a separate read/write handle, the shell reopens staging with `GENERIC_READ | DELETE`, holds a read-capable parent-directory handle opened with `FILE_FLAG_BACKUP_SEMANTICS`, and calls `SetFileInformationByHandle` with `FileRenameInfo`, a null root directory, an absolute destination, and a zeroed rename union (`ReplaceIfExists = false`). The path existence check remains advisory; the operating-system rename result decides a concurrent no-replace collision, and `ERROR_ALREADY_EXISTS` or `ERROR_FILE_EXISTS` maps to `FinalPathExistsAtRename`.

The workspace `unsafe_code` lint is `deny`. Its only allowed exceptions are the Windows rename module, `OutputAppendProposal::record_durable_io_success` as the guarded receipt issuer, the trusted append callsite in `jocforge-io/src/atomic_output/mod.rs`, and the in-memory append callsite in `jocforge-io/src/atomic_output/memory.rs`; `scripts/check-boundaries.py` checks the exact source locations and rejects any other unsafe use or allow. Domain, application, CLI and all other I/O code remain denied. The Windows rename behavior was verified in the host's local NTFS workspace test directory, including a destination created by a competing process after preflight. UNC, ReFS, reparse-point or ancestor stability, and crash durability are not established. On Unix the final operation links the fully synced staging inode into the same directory, then removes the staging name and syncs the parent. A competing destination wins atomically. A staging unlink failure after publication leaves the attempt in the exposure-uncertain state.

当前实际 crate 依赖图：

```mermaid
flowchart TD
  CLI --> Pipeline
  Pipeline --> Application
  Pipeline --> IO
  Wasm --> Pipeline
  Wasm --> Application
  Wasm --> IO
  Wasm --> Domain
  Validation --> Application
  Validation --> IO
  Validation --> Domain
  Application --> Domain
  IO --> Domain
```

`jocforge-pipeline` is the encode pipeline layer: it owns input preparation, the meter prepass, the spatial callback loop, source-frame staging and the F15 publication, and it is the only place that combines application owner roots with io adapters. It is a library with no process entry and no argument parser. It also owns the provider-asset embedding build script, because the embedded approved bundles are pipeline runtime inputs rather than process settings. `jocforge-cli` keeps the binary, the argument parser and the exit-code mapping, and re-exports the pipeline modules under their historical names for its integration tests. `jocforge-wasm` is a second composition root over the same library: it depends on the pipeline, application, io and domain crates, accepts only in-memory bytes, and never links the CLI package or its parser.

Domain's `parallel` feature stays on for native builds and off when the pipeline is built for wasm32. The wasm crate then runs the same DSP closures in input order.

CLI is the selected-input composition root for the reader-to-application meter handoff. It reaches io and application only through the pipeline library, so the native and browser entry points share one encode path instead of two. The wasm crate is a second composition root for the same prepared bytes and does not own a separate DSP path. It may depend on IO to stage the in-memory PCM cursor and on Application to bind the resulting domain-owned frame values to the meter/OAR stage. Application remains independent of IO; neither the CLI nor the pipeline performs codec or DSP arithmetic, and the executable `main` remains process orchestration.

Domain 内部只通过批准的类型化契约传值。`integrity` 使用 `timeline` 的 source、dispatch 和 published-AU newtypes，并只依赖已登记的 checksum 与 provider 校验模块。`reader_eof` 和 `integrity` 各自拥有局部 committed state；两者都未接入全局 CallbackTransaction。其他模块的实现状态以 `IMPLEMENTATION-MAP.json` 为准。

Domain 不得依赖 CLI、I/O、进程或环境变量。application 保持纯协调并只依赖 domain；pipeline 负责把 io 适配器与 application 的 typed values 组合成选定档位的编码链路，CLI 只保留进程入口与参数解析，不得把领域计算放入 main。io 只做文件适配，validation 只做独立检验。外部解码/比较进程只允许出现在 validation shell，不能充当生产编码核心。

`integrity` 在 domain 内解析调用者传入的 keyless provider bytes，并计算 canonical provider digest。它不读取 provider 文件，也不访问认证材料。provider 的文件读取和 manifest 适配仍属于未来 I/O 边界。

F13 metadata owner 只消费调用者注入并经身份校验的 clean provider/wrapper values；production domain 不读取文件、进程或环境。`MetadataBodiesProposal` 可以依赖 J05/reader receipts 的 immutable values，但不能读写 F04/F05 owner state；ID2 读取同代 ID11 body，ID1 读取 typed measurement projection。`stage_source` 只产生 owned metadata after-state，不调用 application、I/O、validation 或 parent commit。

F04C composer 只在 `domain/spatial` 内组合现有 component/LFE/reader/receiver/fitting proposals。它可以把 immutable J05 projection交给 `domain/joc`，但 F05 不得回写或重跑 F04。相应地，F13 只接收 F05 body proposal，不能操作 temporal/geometry/sequence；F05 也不能 push/pop metadata queues。三层之间只通过 typed value/proposal/receipt 单向连接。

F05JL synthetic coordinator validator 只在 `cfg(test)` 编译，不形成 production API/root，也不执行 producer。production `coefficient_fitting`/`dispatch_state` 是另一条明确登记的 pure proposal slice；它不得读取 synthetic expected material。`serde_json` 的 `float_roundtrip` 仅用于 test canonical material，production dependency features 不变。

Selected F01E job-configuration parsing uses the approved exactly pinned `roxmltree` crate with its approved default feature set. The parser consumes caller-provided UTF-8 XML as an immutable domain value; domain still performs no filesystem, process, or environment I/O. No general-purpose XML retrieval or external entity resolution path is enabled.

production crate 不得依赖 validation。validation 可以依赖 domain、application 和 io，但只能做外部比较。禁止可变全局状态、string map 核心状态、跨模块私有 state 写入、catch-all util、算法 feature 分叉、数千行 orchestrator 或对历史源文件的 include/path 引用。

F05R56 domain stage 仅接受调用者提供的不可变 callback inputs；selected profile constants are pinned to approved `MANIFEST.json` assets by input-only tests and boundary checks, with no runtime file or environment reads. F05O Type11 writer 输出必须经 Type11 wire decoder 重新解码后才能进入 reader56 materializer；不得把 writer-side rows 当作 decoded rows。F05R56 产生的 pending receipt 在 `spatial_control` parent admission 前不可供 F04C/F04R/F05JC 使用。

F08 `math-generated-v1` provider 使用已锁定的 `sha2` 与 `serde_json` 对调用者提供的字节做精确文件身份、schema、维度、finite 与 permutation 校验；domain 不自行读取参数文件，不回退到历史 D01-D04 表，也不把 provider 值暴露为可变状态。

Profile 只能包含 `PROFILE-DIMENSIONS.md` 登记的七个维度和唯一 supported row。每次新增依赖或 profile variant 都须先修改批准架构和边界检查。

F01E.1 的 selected job-XML parser 使用 `roxmltree` 0.21.1，将调用者提供的 UTF-8 XML bytes 解析为只读 DOM。调用端先按 F01E 拒绝 `DOCTYPE`/`ENTITY` 字样；该依赖不读取文件或网络。它只服务选定 job-XML 配置归一化，不得扩展为任意 ADM graph/XML 语义解析。
