#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist
printf '%s  %s\n' '60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe' models/ggml-base.bin | shasum -a 256 -c -
# Build fresh staging trees; never merge in files from an earlier archive.
stage=$(mktemp -d "$PWD/build/stage.XXXXXXXX")
common() {
    mkdir -p "$1/notices"
    cp notices/*.txt "$1/notices/"
    cp LICENSE README.md BUILDING.md EVIDENCE.md "$1/"
    mkdir -p "$1/docs"
    cp docs/banner.svg docs/dictation.png docs/install.md docs/recovery.md docs/vocabulary.md docs/automation.md "$1/docs/"
    cp models/ggml-base.bin "$1/"
}
if [[ ${1:-all} != cross ]]; then
    app="$stage/MyVoice.app"
    bin="$app/Contents/MacOS"
    res="$app/Contents/Resources"
    mkdir -p "$bin" "$res"
    cp packaging/Info.plist "$app/Contents/"
    cp packaging/MyVoice.icns "$res/"
    cp target/release/myvoice build/mac/whisper-cli "$bin/"
    common "$res"
    plutil -lint "$app/Contents/Info.plist"
    codesign --force --sign - --timestamp=none "$bin/whisper-cli"
    codesign --force --sign - --timestamp=none "$app"
    codesign --verify --deep --strict "$app"
    "$bin/myvoice" --doctor
    "$bin/myvoice" --transcribe build/reference.wav | grep -i 'your country'
    "$bin/myvoice" --smoke-ui
    python3 packaging/archive.py "$app" "$stage/MyVoice-macOS-arm64.zip"
    mv "$stage/MyVoice-macOS-arm64.zip" dist/
fi
if [[ ${1:-all} != mac ]]; then
    lin="$stage/MyVoice-linux-x86_64"
    win="$stage/MyVoice-windows-x86_64"
    common "$lin"; common "$win"
    cp build/linux/myvoice build/linux/whisper-cli "$lin/"
    cp packaging/icon.png "$lin/MyVoice.png"
    cp build/windows/MyVoice.exe "$win/MyVoice.exe"
    cp build/windows/myvoice-cli.exe build/windows/whisper-cli.exe "$win/"
    python3 packaging/archive.py "$lin" "$stage/MyVoice-linux-x86_64.tar.gz"
    python3 packaging/archive.py "$win" "$stage/MyVoice-windows-x86_64.zip"
    mv "$stage/MyVoice-linux-x86_64.tar.gz" "$stage/MyVoice-windows-x86_64.zip" dist/
fi
python3 packaging/checksums.py dist
printf 'Staging directory: %s\n' "$stage"