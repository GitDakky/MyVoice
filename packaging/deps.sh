#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p build models
revision=4979e04f5dcaccb36057e059bbaed8a2f5288315
model=models/ggml-base.bin
check() {
  printf '%s  %s\n' '60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe' "$1" | shasum -a 256 -c -
}
if [[ ! -f "$model" ]]; then
  curl -fLsS --proto '=https' --proto-redir '=https' --retry 3 https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin -o "$model.part"
  check "$model.part"
  mv "$model.part" "$model"
fi
check "$model"
if [[ ! -d build/upstream/.git ]]; then
  git clone --depth=1 --branch v1.8.2 https://github.com/ggml-org/whisper.cpp.git build/upstream
fi
test "$(git -C build/upstream rev-parse HEAD)" = "$revision"
git -C build/upstream archive --format=tar.gz -o "$PWD/build/whisper.cpp.tar.gz" "$revision"
mkdir -p build/whisper
tar -xzf build/whisper.cpp.tar.gz -C build/whisper
cp build/whisper/samples/jfk.wav build/reference.wav
