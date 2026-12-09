# Building

## Requirements

- Rust 1.89 or newer (developed with 1.99, edition 2024)
- FFmpeg **development** libraries (headers + import libs) and libclang — see below
- Windows: MSVC toolchain
- Linux: `libfontconfig1-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libasound2-dev` (Debian/Ubuntu names)
- macOS: Xcode command-line tools

```
cargo build --workspace --release
cargo test --workspace
cargo run -p yarumi --release
```

Logging: set `RUST_LOG=debug` (default `info`).

Tests that need media generate it with the `ffmpeg` command-line tool; without it they print
`SKIPPED` and pass without verifying anything. Hardware-dependent tests (audio device, GPU encoders)
also print `SKIPPED` when the hardware is absent.

## FFmpeg and libclang

The media backend uses `ffmpeg-next` 9.1 (developed against FFmpeg 9.1), which runs `bindgen` and links
the FFmpeg libraries:

- **Windows** (developed this way):
  ```
  winget install Gyan.FFmpeg.Shared LLVM.LLVM
  ```
  Then set, for your user:
  - `FFMPEG_DIR` = the extracted `ffmpeg-*-full_build-shared` folder (contains `include/`, `lib/`, `bin/`)
  - `LIBCLANG_PATH` = `C:\Program Files\LLVM\bin`
  - add `%FFMPEG_DIR%\bin` to `PATH` (the DLLs must be found at run time — a missing DLL makes the app
    exit or wait on a hidden loader error)
  - if bindgen reports `errno.h` not found, set `BINDGEN_EXTRA_CLANG_ARGS` to `-I"<MSVC>\include"
    -I"<Windows Kits>\Include\<ver>\ucrt" -I"…\um" -I"…\shared"` for your VS / Windows SDK versions.
- **Linux**: `libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev
  libavfilter-dev libavdevice-dev clang pkg-config`
- **macOS**: `brew install ffmpeg pkg-config`

Transcription (whisper.cpp through `whisper-rs`) is compiled from source, so the build also needs **CMake**
and a C++ compiler (MSVC, gcc or clang), and libclang for its bindings (`LIBCLANG_PATH`, as above). On a
Windows machine where CMake picks a Visual Studio version that is not installed, set
`CMAKE_GENERATOR=Visual Studio 17 2022` (or your version). The `yarumi-transcribe` crate builds without
whisper.cpp when its default `whisper` feature is off, but the app does not expose a switch for that yet.

Which encoders are available depends on how your FFmpeg was built and on your drivers; the Export
workspace lists every candidate with the reason it cannot be used.

## Regenerating the icon

`python scripts/make_icon.py assets/icons` (standard library only).

## Portable Windows build (testing only)

```
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

With the environment above set, this builds in release mode and writes `dist\yarumi-<version>-windows-x64\`
(and a `.zip` of it; `-NoZip` skips that). The folder holds `yarumi.exe`, the FFmpeg DLLs from
`%FFMPEG_DIR%\bin`, FFmpeg's licence, README, CHANGELOG and THIRD_PARTY_NOTICES. Before writing the zip,
the script runs `yarumi.exe --version` with a PATH that has no FFmpeg on it, so a build that only works
because of your own PATH fails there.

### Setup program

The script then builds `dist\yarumi-<version>-windows-x64-setup.exe` (`-NoSetup` skips it). It is the
`yarumi-setup` binary from `crates/installer`, written in Rust with a small Slint window, with the folder
embedded as a .tar.gz (the `YARUMI_SETUP_PAYLOAD` variable points the build at it; built without it, the
setup says it is empty).

- Installs for the current user into `%LOCALAPPDATA%\Programs\Yarumi` (Browse… picks another parent
  folder), with a progress bar, then offers to open Yarumi. No administrator rights.
- Adds a Start menu shortcut and a Settings → Apps entry whose Uninstall runs `yarumi-uninstall.exe`.
- The same safety rules as `install.ps1`: it replaces only an earlier Yarumi install or an empty folder,
  and an install folder still in use (Yarumi running) is refused before anything is deleted.
- `yarumi-setup.exe --silent [--dir <folder>] [--no-shell-integration]` installs without a window;
  `yarumi-uninstall.exe --silent` removes without asking. Uninstalling keeps projects and settings.

### GitHub Actions

`.github/workflows/ci.yml` runs fmt, clippy, tests and a release build on Windows, Linux and macOS for
pushes to main and pull requests. `.github/workflows/package.yml` (run by hand, or by a `v*` tag) runs
the packaging script on Windows, installs the setup silently on the runner, starts the installed
`yarumi.exe --version` with only its own DLLs, uninstalls it and checks that the folder, the shortcut and
the Apps entry are gone, then uploads the setup and the zip as artifacts. A tag also makes a **draft**
release; publishing it is left to a person because the licences are not settled. Both workflows use the
FFmpeg 9.1 shared build from gyan.dev that development uses.

### Per-user install with PowerShell

The folder also carries `install.ps1` and `uninstall.ps1`:

```
powershell -ExecutionPolicy Bypass -File install.ps1
```

This copies the folder to `%LOCALAPPDATA%\Programs\Yarumi`. It adds a Start menu shortcut and an entry
under Settings → Apps whose Uninstall runs `uninstall.ps1`. No administrator rights are needed.

- `-InstallDir <folder>` installs elsewhere.
- `-NoShellIntegration` skips the shortcut and the Apps entry.
- Reinstalling replaces only an earlier Yarumi install (marked by `yarumi-install.txt`) or an empty
  folder, never unknown data.
- Uninstalling keeps your projects and settings (`%APPDATA%\Yarumi`).

### Code signing

Pass the SHA-1 thumbprint of a code-signing certificate from your certificate store to sign Yarumi's own
files: `yarumi.exe`, `yarumi-uninstall.exe` and the setup with `signtool` from the Windows SDK, and the `.ps1` scripts with
`Set-AuthenticodeSignature`.

```
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -SignCert <thumbprint> -TimestampUrl <your CA's RFC 3161 URL>
```

You can also set `YARUMI_SIGN_CERT_THUMBPRINT` and `YARUMI_SIGN_TIMESTAMP_URL`. Without a timestamp the
signature stops validating when the certificate expires. Without a certificate the build is unsigned and
the script says so. The FFmpeg DLLs are not re-signed.

This is not a release. The licences for redistribution are not settled (see THIRD_PARTY_NOTICES.md), so
do not publish the output. There is no MSI. Signing has not been exercised: this project has no
code-signing certificate.

## macOS and Linux test builds

```
scripts/package-macos.sh     # dist/Yarumi.app and a zip
scripts/package-linux.sh     # dist/yarumi-<version>-linux-<arch>/ and a tar.gz
```

The macOS script copies the FFmpeg dylibs the binary links, plus every non-system library they need, into
`Contents/Frameworks` and rewrites the references to `@rpath`. It signs ad hoc unless
`YARUMI_MAC_SIGN_IDENTITY` names a Developer ID identity. Notarizing is left to you. The Linux script
bundles the FFmpeg `.so` files from `FFMPEG_DIR/lib` when it is set (otherwise the system's FFmpeg is
used), adds a `yarumi` launcher, a `.desktop` entry and per-user `install.sh` / `uninstall.sh`. Both run
`--version` from the finished bundle. **Neither script has been run on macOS or Linux yet**: they were
written on Windows and only syntax-checked.
