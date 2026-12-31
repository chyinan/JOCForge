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

Full-file ADM has no C ABI; encode_adm runs the wheel's matching CLI with separate arguments, without
PATH lookup or a shell. It does not reconstruct original ADM from PCM. The CLI retains its
file and overwrite/error behavior; nonzero exit raises subprocess.CalledProcessError. This facade
intentionally does not mirror every CLI option. The first wheel is a native host candidate, not
a universal or manylinux certificate. Verify wheel installation, portable tags/dependencies,
notices, and smoke tests on each target before any public release.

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
failure. Use your own temporary filenames when running concurrently.

### Official release configuration (maintainers)

The normal GitHub Release and crates.io publish jobs remain independent. The
`Python wheels` workflow builds and install-tests Linux (manylinux_2_28 x86-64),
Windows x86-64, and macOS ARM64 and Intel. The Python support floor is 3.10; CI's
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
