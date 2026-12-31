#!/usr/bin/env bash
# Run inside the official manylinux_2_28_x86_64 image.
set -euo pipefail
curl --proto '=https' --tlsv1.2 --fail --silent --show-error https://sh.rustup.rs |
  sh -s -- -y --profile minimal --default-toolchain 1.89.0 --no-modify-path
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_BUILD_TARGET=x86_64-unknown-linux-gnu
python=/opt/python/cp312-cp312/bin/python
"$python" python/tests/test_release_gate.py
"$python" -m pip install 'setuptools>=77' wheel twine
"$python" -m pip wheel ./python --no-build-isolation --no-deps -w raw-python-wheel
auditwheel repair --plat manylinux_2_28_x86_64 -w python-wheels raw-python-wheel/*.whl
auditwheel show python-wheels/*.whl
"$python" -m twine check --strict python-wheels/*.whl
"$python" python/ci/smoke_wheel.py python-wheels "target/$CARGO_BUILD_TARGET/release" --c-baseline
