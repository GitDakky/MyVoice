#!/usr/bin/env bash
set -euo pipefail
cargo build --locked --release --target x86_64-unknown-linux-gnu --target x86_64-pc-windows-gnu --bin myvoice
mkdir -p /out/linux /out/windows
cp /work/target/x86_64-unknown-linux-gnu/release/myvoice /out/linux/
cp /work/target/x86_64-pc-windows-gnu/release/myvoice.exe /out/windows/myvoice-cli.exe
# GUI and CLI have identical Rust code. Link a Windows GUI entry point to avoid a console window.
cargo rustc --locked --release --target x86_64-pc-windows-gnu --bin myvoice -- -C link-arg=-mwindows
cp /work/target/x86_64-pc-windows-gnu/release/myvoice.exe /out/windows/MyVoice.exe
for exe in /out/windows/*.exe; do
    printf '%s\n' "$exe"
    x86_64-w64-mingw32-objdump -p "$exe" | awk '/DLL Name|Subsystem[[:space:]]+[0-9]+[[:space:]]+\(Windows/{print}'
done
