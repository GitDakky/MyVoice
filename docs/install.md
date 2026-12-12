# Installing MyVoice

[Return to MyVoice](../README.md) · [Releases](https://github.com/GitDakky/MyVoice/releases) · [Agent prompt](../README.md#install-with-an-agent)

Use the files under **Assets** on the same release. A platform archive includes the speech model. The source archives do not. Download the matching archive and `SHA256SUMS.txt` to a new folder. You need room for both the download and its extracted contents.

## Install with Python 3.10 or newer

Download [install.py from the pinned tag](https://github.com/GitDakky/MyVoice/blob/v0.1.0-alpha.1/install.py) and review it before running it. Do not pipe a download into a shell. Use an ordinary user account. The installer downloads only the matching archive and checksum list, verifies the digest, then checks the archive as it extracts it into a private staging directory. It won't replace an existing destination, run the app or change permissions in your system settings.

```sh
# macOS / Linux, from the directory containing the reviewed script
python3 install.py
# Or use an offline folder containing both the archive and SHA256SUMS.txt
python3 install.py --from-dir ./downloads
```

On Windows use `py -3 install.py` or `py -3 install.py --from-dir .\downloads`. Run only one of the install commands. To install side by side, add `--dest` and a new directory name (a new `.app` path on macOS).

Use private local folders under your control. Both `--from-dir` and `--dest` accept plain relative or absolute paths. The installer rejects `..`, symbolic links anywhere in the path, Windows junctions and other reparse points. On Windows, use a local drive rather than a network share. If your Downloads folder is redirected, copy the archive and checksum list to a new local folder first. Don't move or replace files while installation is running.

| Platform | Default destination | CLI inside it |
| --- | --- | --- |
| macOS | `~/Applications/MyVoice.app` | `Contents/MacOS/myvoice` |
| Windows | `%LOCALAPPDATA%\Programs\MyVoice` | `myvoice-cli.exe` |
| Linux | `~/.local/opt/MyVoice` | `myvoice` |

After installation, run the CLI with `--version`, `--doctor` and `--check-ui` separately. None starts the microphone. `--doctor` returns JSON; `"ok":true` means it found the bundled engine and model, not that it verified their contents. The checksums and archives come from the same account. If you don't trust the publisher or the OS blocks execution, stop.

## Verify before opening

Run the command for your system in the download folder. Compare the whole 64-character result with the line for the **exact filename** in `SHA256SUMS.txt`. Stop if it is missing, duplicated or different. A matching hash detects corruption, not a compromised publisher account. These alpha builds do not have independently verified publisher signatures.

```sh
# macOS
shasum -a 256 MyVoice-macOS-arm64.zip
# Linux
sha256sum MyVoice-linux-x86_64.tar.gz
```

```powershell
# Windows PowerShell
Get-FileHash -Algorithm SHA256 .\MyVoice-windows-x86_64.zip
```

## macOS

Check **Apple menu → About This Mac** for Apple silicon and macOS 15 or later. Open the ZIP in Finder and move `MyVoice.app` to your user’s Applications folder. Do not replace an existing app without backing it up. The app is ad-hoc signed, not notarized. If macOS blocks it, use a reviewed local build or wait for a signed release. Do not remove quarantine or disable Gatekeeper.

Microphone access is needed only to record. If you declined it, use **System Settings → Privacy & Security → Microphone**. To transcribe an existing file without requesting microphone access, use Import audio.

## Windows

Use x64 Windows. Right-click the ZIP, select **Extract All**, then open the extracted `MyVoice-windows-x86_64` folder. Keep `MyVoice.exe`, `myvoice-cli.exe`, `whisper-cli.exe` and `ggml-base.bin` together. Run `MyVoice.exe` for the desktop, or open PowerShell in the folder for the CLI. If Windows blocks this unsigned executable, do not disable security controls. Use a reviewed source build or wait for a signed release.

## Linux

Use an x86-64 desktop with glibc 2.35 or later, ALSA input, OpenGL and X11 or Wayland. In a fresh directory:

```sh
tar -xzf MyVoice-linux-x86_64.tar.gz
cd MyVoice-linux-x86_64
./myvoice --version
./myvoice
```

On Debian, check `libasound2` or `libasound2t64`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libx11-6`, `libxcb1`, `libxi6`, `libxcursor1`, `libxrandr2`, `libgl1`, `libegl1` and your graphics driver. File dialogs use the desktop’s XDG portal. If there’s no picker, drag a recording onto the app. Wayland users can record with the button. For a read-only USB drive, copy the entire directory to a writable, executable location in your home directory first.

## Common problems

| Symptom | Check |
| --- | --- |
| Missing model or engine | Re-extract the complete platform archive. In Settings, reset a custom model that moved. |
| Profile not saved | Close other copies of MyVoice and choose **Retry save**. If the on-disk profile has changed, copy any text you need before reopening. **Close without saving** discards unsaved changes and can leave earlier history on disk. |
| Device not found | Select **System default** or refresh **List inputs**. Check the OS input meter and microphone permission. |
| Wrong language or missing words | Try a specific language code, check input level, and listen for background noise. Translation always targets English. |
| Shortcut has no effect | Check for a conflicting shortcut. Change the binding or use the recording button. |
| No supported track | Export the original as PCM WAV. Renaming the extension does not convert the codec. |

## Update or uninstall

Close MyVoice. Install a new release side by side, verify it, then remove the old application bundle or extracted directory. The app does not update itself. A different version may read the same profile; back it up before switching versions if you want to keep settings or history.

For removal, turn off history and confirm the save succeeded before quitting. Remove the application directory. To reset preferences too, remove only the MyVoice profile after confirming its contents. The normal profile locations are:

* macOS: `~/Library/Application Support/org.MyVoice.MyVoice/profile.json`
* Windows: `%LOCALAPPDATA%\MyVoice\MyVoice\data\profile.json`
* Linux: `$XDG_DATA_HOME/myvoice/profile.json` or `~/.local/share/myvoice/profile.json`

Exported files, backups and clipboard contents are separate. Deleting a profile is not secure erasure.
