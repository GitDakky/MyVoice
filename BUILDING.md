# Rebuilding MyVoice

First build requires Rust/Cargo, Git, Bash, CMake, curl, Perl shasum, tar, Python 3.10+ and an internet connection. The development build uses Rust 1.100.1, macOS Command Line Tools (no full Xcode installation), and an isolated Debian-based Docker builder on an arm64 Mac. Cargo.lock pins crate versions. To refresh third-party disclosures after changing dependencies use `python3 packaging/notices.py` and review upstream notices. The archive includes the application's source and scripts, not Cargo's cache, Git history, third-party source trees or model weights.

Run from the extracted project root. The first step fetches and verifies a multilingual Whisper Base model and checks out whisper.cpp v1.8.2 (4979e04f5dcaccb36057e059bbaed8a2f5288315). Model SHA-256: `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`. A model from one of the binary packages can instead be placed at `models/ggml-base.bin` before running this step. `packaging/deps.sh` also extracts the JFK test fixture from upstream. Use a fresh checkout or clean build directory.

```bash
bash packaging/deps.sh
# Apple Silicon macOS
bash packaging/mac.sh
bash packaging/package.sh mac
# Linux and Windows x86-64 cross-build via Docker on macOS or Linux
bash packaging/cross.sh
bash packaging/package.sh cross
```

The outputs are in `dist/`. The packaging script creates unique staging trees in `build/` so it does not merge with a previous build. If you build both targets you can run `bash packaging/package.sh` once instead. `packaging/Dockerfile` provisions GNU/Linux and MinGW x64 toolchains; the target cache lives in `myvoice-compiler-cache` and the Cargo registry in `myvoice-cargo`. The CLI and GUI use the same Rust code. On Windows only the PE subsystem differs. The Windows CPU engine uses the older MinGW target flag to omit an optional scheduler power hint unsupported by its headers. The included icons were generated with `packaging/icon.swift` using macOS AppKit; no Swift code is needed at runtime.

Each packaging run replaces `dist/SHA256SUMS.txt` with SHA-256 digests for the platform archives currently in `dist/`. This supports `python3 install.py --from-dir dist` after a single-platform build. Start with an empty `dist/`: a new checksum does not prove an older archive came from this revision. Never share a Cargo target directory between different source snapshots.

## Verification

```bash
cargo fmt --all --check
python3 -B -m unittest discover -s tests -v
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
# With engine and model built in the native development tree:
cargo test --locked --release -- --include-ignored
# Smoke check: real window opens and closes, no recording
./target/release/myvoice --smoke-ui
# After packaging all three platforms, as an ordinary user:
python3 -B tests/release.py
```

`tests/release.py` checks the SHA-256 list, opens the three archives and runs the offline installer against each in a fresh temporary directory. That checks extraction, not execution on the other operating systems. To check a set of downloaded assets, pass `--dist /path/to/downloads`. In a clean Git checkout of the released revision, add `--require-source` to require the source archive and compare every tracked file. Run without Python optimization so the assertions are active.

### Prepare release assets

After rebuilding all three platforms from the same clean Git checkout, create the source ZIP from that commit. Run these commands on macOS or Linux. Stop if any step fails.

```bash
set -eu
test -z "$(git status --porcelain)"
git archive --format=zip --prefix=MyVoice-0.1.0/ --output=dist/MyVoice-source.zip HEAD
python3 -B packaging/checksums.py dist --include-source
python3 -B tests/release.py --require-source
(cd dist && shasum -a 256 -c SHA256SUMS.txt)
```

The release manifest must list the source ZIP and all three platform archives. If you repackage any platform, recreate the source ZIP and repeat the final checks. Verify downloaded release files against the local digests before announcing the release.

### Native builds

To build natively on other machines, install a current Rust toolchain, a C++ compiler, CMake and the OS's native GUI and audio development packages (including ALSA and pkg-config on Linux). `cargo build --locked --release` produces the application. Build the `whisper-cli` CMake target with `BUILD_SHARED_LIBS=OFF` and `GGML_NATIVE=OFF` from the pinned engine source; keep the executable and `ggml-base.bin` beside the Rust binary, as shown in `packaging/package.sh`. These are portable bundles rather than installers. The scripts above are the tested build path, not a guarantee of identical binaries across different compilers.

## Isolated desktop test

The desktop test deliberately uses an isolated virtual microphone, X11 server and clipboard; do not run `tests/desktop.sh` on a personal desktop. Start from an extracted Linux package with the model and executable side by side. The Docker build steps require network access. Test execution runs with networking disabled.

```bash
docker build --platform linux/amd64 -t myvoice-test:trixie -f packaging/runtime.Dockerfile packaging
docker build --platform linux/amd64 -t myvoice-desktop-test -f packaging/desktop-test.Dockerfile packaging
mkdir -p build/qa build/test-linux
tar -xzf dist/MyVoice-linux-x86_64.tar.gz -C build/test-linux
docker run --rm --network none --platform linux/amd64 \
 -v "$PWD/build/test-linux/MyVoice-linux-x86_64:/app:ro" \
 -v "$PWD/build/reference.wav:/recording.wav:ro" \
 -v "$PWD/tests/desktop.sh:/desktop.sh:ro" -v "$PWD/build/qa:/results" \
 myvoice-desktop-test timeout 135s xvfb-run -a bash /desktop.sh
```

The test starts dictation via Ctrl+Shift+Space, plays the fixture into a null sink's monitor, stops with the same shortcut, waits for local inference, clicks Copy and checks the clipboard. It then starts another capture with the editor focused, tries typing and clearing, cancels, and checks that the original transcript survived. Once the microphone stops, the same controls must work again. On Linux hosts the `build/qa` bind mount must be writable to the container's unprivileged test user.
