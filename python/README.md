# JOCForge for Python (candidate)

Build from a complete JOCForge checkout on a native host with Rust and Python:
`python -m pip wheel ./python --no-deps -w dist`. Install the resulting wheel into a new
environment. Wheels include the matching native encoder and command-line binary; installation
does not fetch executables at runtime. By default this builds a local development-version wheel.
Stable-version wheel publication is gated by maintainer setup (below).

```python
import numpy as np
import jocforge

block = np.zeros((8193, 12), dtype=np.float32)
data = jocforge.encode_pcm(block, layout="7.1.4", dialnorm=-24)
jocforge.encode_adm("mix.adm.wav", "mix.ec3")
```

For large inputs, supply bounded chunks of native-endian float32 samples, not the whole soundtrack:

```python
with jocforge.Encoder("7.1.4", dialnorm=-24) as enc, open("mix.ec3", "xb") as out:
    for block in my_pcm_blocks:
        for au in enc.push(block):
            out.write(au.data)
    for au in enc.finish():
        out.write(au.data)
    print(enc.latency())
```

The in-process PCM encoder uses the existing C ABI. Shape is (sample frames, physical speakers);
48 kHz only, finite −1..+1. No resampling, transposition or automatic loudness measurement.
Float32 strided arrays are supported through a private contiguous snapshot per push. Declare
the input layout explicitly (the two eight-channel layouts are not interchangeable).
7.1.4 defaults to FL FR FC LFE SL SR BL BR TFL TFR TBL TBR; pass a sequence of roles as
`channel_order` for another physical ordering. Dialnorm is mandatory (−31..−1); the default
output is idx3 / 1024 kbps, with both DRC profiles set to none. See the native
[fixed-speaker contract](https://github.com/chyinan/JOCForge/blob/main/docs/architecture/fixed-speaker-pcm.md)
for the nine layouts, output restrictions and timing semantics.

Forward every AU in order. AU data are independent bytes including all selected substreams.
PTS, valid and leading skipped samples use the 48 kHz programme clock; they are not wall time.
Call finish exactly once; close does not encode or flush implicitly. Unobserved latency measurements
are None. Calls on one handle are serialized. A native error closes that handle; use a new session.
One-shot encode_pcm holds its input and output in memory. For huge inputs, bound the block size.

## Full-file customization

`encode_adm` and `encode_pcm_file` run the wheel's matching CLI with separately
passed arguments, without PATH lookup or a shell. They preserve native file,
overwrite and error behavior; nonzero exit raises `subprocess.CalledProcessError`.
The fixed-speaker array interface does not reconstruct original ADM objects.

| Setting | `Encoder` / array `encode_pcm` | `encode_pcm_file` | `encode_adm` |
| --- | --- | --- | --- |
| Input | 48 kHz float32 array | WAVE or raw PCM file | ADM BWF or XML job |
| Input layout / channel order | `layout`, `channel_order` | `channel_layout`, `channel_order` | Native ADM metadata |
| Output reconstruction | `joc_layout` numeric index | `joc_layout` index or CLI name | `joc_layout` index or CLI name |
| Carrier / aggregate bitrates | `bitrate_kbps` (carrier) | `bitrate_kbps` or `total_rate_kbps` | `bitrate_kbps` or `total_rate_kbps` (XML rate as documented) |
| Coded object count | Native C ABI (15) | `joc_objects` | `joc_objects` |
| Surround EX | Not exposed in C ABI | Native CLI behavior | `surround_ex` |
| DRC and loudness | `line_drc`, `rf_drc`, required `dialnorm` | `line_mode_drc_profile`, `rf_mode_drc_profile`, optional `custom_dialnorm` | XML job |
| Container / advanced substream signalling | Elementary AU bytes | Elementary EC-3 | `container`, `carriage`, `etsi_strict`, `emdf_profile`, `block_partition`, `dependent_count`, `lfe_owner` |
| Experimental one-pass Flat7x opt-in | Not exposed in C ABI | `experimental_flat7x` | Native file Flat7x layout |
| XML job and preflight | No | No | `job_xml`, `preflight_only` |

### ADM BWF

Omit settings to use the native CLI's defaults (idx3 / 1024 kbps for ordinary
raw output, 1664 kbps total for CMAF without an explicit rate). Explicit
carrier and total rate flags are mutually exclusive. All output restrictions
are enforced by the native CLI; not every combination is legal. The accepted
layout names are idx0 through idx4 and flat7x (alias for idx1).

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

The remaining ADM CLI switches have direct keyword equivalents:
`joc_objects` (8, 12 or 15), `surround_ex` (0–2), `carriage` (skipfld, auxdata,
etsi, legacy-ac3), `emdf_profile` (etsi, strict, deployed), `etsi_strict`,
`block_partition` (6, 3+3, 2+2+2, 1x6), `dependent_count` (0–6), and
`lfe_owner` (independent, dependent, replace-independent, none). In XML mode
the job supplies the input/output and carrier rate; pass no positional paths
or explicit carrier-rate override. The native implementation decides which
other switches are legal with XML. For CMAF XML jobs the native CLI accepts
container/total-rate options and uses a 640 kbps XML carrier. See
[XML jobs](https://github.com/chyinan/JOCForge/blob/main/docs/site/jobs.md),
[substream restrictions](https://github.com/chyinan/JOCForge/blob/main/docs/site/substreams.md)
and [containers](https://github.com/chyinan/JOCForge/blob/main/docs/site/containers.md).

### Fixed-speaker files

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

`input_format` accepts s16le, s24le, s32le or f32le; raw requires
`sample_rate=48000` and `channel_layout`. WAVE infers sample format and rate
from its header. Omitting `custom_dialnorm` retains native automatic file metering.
The native CLI validates additional settings (`joc_objects`,
`total_rate_kbps`, `experimental_flat7x` and all other file flags).
`encode_pcm_file` uses filesystem paths only; for live PCM use `Encoder` and
its C ABI features above. There is no arbitrary CLI-argument escape hatch.

Verify wheel installation, portable platform tags/dependencies, notices,
and smoke tests on each target before any public release.

### Reproduce native parity checks (Linux)

Build the wheel above and install it in a fresh venv. From the repo root, compile the stock
C example against the same release ABI and generate the existing synthetic ADM test fixture:

```sh
cc -std=c17 -Icrates/jocforge-capi/include crates/jocforge-capi/examples/encode_speaker_tone.c \
  -Ltarget/release -Wl,-rpath,"$PWD/target/release" -ljocforge_capi -o /tmp/jf-c
/tmp/jf-c /tmp/jf-c.ec3        # new filename; the example refuses overwrite
rustc --edition=2024 scripts/generate-wasm-test-adm.rs -o /tmp/jf-adm
/tmp/jf-adm /tmp/jf-synthetic.wav
JOCFORGE_CLI="$PWD/target/release/jocforge" JOCFORGE_C_FIXTURE=/tmp/jf-c.ec3 \
  JOCFORGE_ADM_FIXTURE=/tmp/jf-synthetic.wav python -I python/tests/test_installed.py -v
```

The suite checks complete native output (not a decoded tolerance), irregular chunks versus one
push, physical-role permutation, PTS and tail, invalid PCM and sample rate, and ADM subprocess
failure. Advanced installed tests also compare raw JOC object budgets, Flat7x/Surround EX, CMAF, substream partition and LFE options, XML jobs/preflight, WAVE metering and raw PCM file options against the independent native CLI. Use your own temporary filenames when running concurrently.

### Official release configuration (maintainers)

The normal GitHub Release and crates.io publish jobs remain independent. The
`Python wheels` workflow builds and install-tests Linux (manylinux_2_28 x86-64),
Windows x86-64, and macOS ARM64 and Intel. On macOS, each wheel has one native
architecture and the stricter deployment floor of both bundled Mach-O binaries,
not the Python interpreter's universal2 tag. The Python support floor is 3.10; CI's
native smoke interpreter is currently 3.12. Linux is repaired and audited in the
official manylinux container. Native runtime dependencies not present on every
target must be resolved before enabling publication.

1. Confirm the official package name `jocforge` on PyPI. A missing package
   does not reserve the name.
2. On PyPI, configure a pending GitHub Trusted Publisher (or a trusted publisher
   on the existing project, if applicable). Use project `jocforge`, owner
   `chyinan`, repository `JOCForge`, workflow `release.yml`, environment
   `pypi`. See [PyPI documentation](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/).
3. In GitHub, configure environment `pypi` for protected release tags; enable
   required review as desired. Run **Python wheels** manually on the candidate
   revision and inspect all four tested artifact jobs. PRs touching Python
   package/ABI/workflow inputs also run wheel tests. These runs never publish.
4. After verifying the candidate and publisher setup, set the repository Actions
   variable `PUBLISH_PYPI=true`. Only a newly-created stable `vX.Y.Z` Git tag
   will trigger publication. Rust CLI/C ABI and Python release versions must
   match the tag. The publish job also verifies the tag commit is on main,
   the GitHub Release is non-draft/non-prerelease, and all four tested wheels
   have matching immutable version metadata and platform tags. OIDC is granted
   only to the publishing job. No PyPI password or API token is needed.
5. If an upload partially succeeds, check the version and registry hashes first.
   Do not silently overwrite or skip different artifacts; publish only a
   reviewed missing file set, or use a new release. PyPI files are immutable.

This builds platform binary wheels only, with no implicit source distribution.
No package account/publisher settings or repository variable are changed by this code.
