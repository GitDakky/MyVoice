#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
test "$(uname -m)" = arm64
export MACOSX_DEPLOYMENT_TARGET=15.0
# Avoid putting a local username into Rust panic sites and C/C++ assertions.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/builder"
prefix_map="-ffile-prefix-map=$HOME=/builder"
cmake -S build/whisper -B build/accelerate -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DGGML_METAL=OFF -DGGML_NATIVE=OFF -DGGML_ACCELERATE=ON -DGGML_OPENMP=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0 "-DCMAKE_C_FLAGS=$prefix_map" "-DCMAKE_CXX_FLAGS=$prefix_map"
cmake --build build/accelerate --target whisper-cli -j 4
mkdir -p build/mac
cp build/accelerate/bin/whisper-cli build/mac/
cargo build --release --locked
cargo test --release --locked -- --include-ignored