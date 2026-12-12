#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
docker build -t myvoice-toolchain:bookworm -f packaging/Dockerfile packaging
docker run --rm -v "$PWD:/src:ro" -v "$PWD/build:/out" -v myvoice-compiler-cache:/work -v myvoice-cargo:/usr/local/cargo/registry myvoice-toolchain:bookworm bash -ec 'bash packaging/engines.sh && bash packaging/targets.sh'
