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

`python scripts/make_icon.py` draws the logo (violet Y on black) into `assets/icons/yarumi.png`,
`yarumi-512.png` and `yarumi.ico` with the standard library only. `--art <square image>` uses a picture
instead (needs the ffmpeg CLI); use only art you have the rights to ship. `yarumi.ico` is embedded in the
Windows `.exe` files through `assets/icons/yarumi.rc`.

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
- It replaces only an earlier Yarumi install or an empty folder,
  and an install folder still in use (Yarumi running) is refused before anything is deleted.
- `yarumi-setup.exe --silent [--dir <folder>] [--no-shell-integration]` installs without a window;
  `yarumi-uninstall.exe --silent` removes without asking. Uninstalling keeps projects and settings.

### Terminal installer

The portable folder (and the zip) carries `yarumi-install.exe`, the same installer for a terminal:

```
.\yarumi-install.exe                       # install into %LOCALAPPDATA%\Programs\Yarumi
.\yarumi-install.exe --dir D:\Apps\Yarumi -y --no-shell-integration
yarumi-install.exe --uninstall [--dir <folder>] [-y]
```

It asks before installing or removing unless `-y` is given (and without a terminal it never assumes yes).

### Code signing

Pass the SHA-1 thumbprint of a code-signing certificate from your certificate store to sign Yarumi's own
files: `yarumi.exe`, `yarumi-install.exe`, `yarumi-uninstall.exe` and the setup, with `signtool` from the
Windows SDK.

```
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -SignCert <thumbprint> -TimestampUrl <your CA's RFC 3161 URL>
```

You can also set `YARUMI_SIGN_CERT_THUMBPRINT` and `YARUMI_SIGN_TIMESTAMP_URL`. Without a timestamp the
signature stops validating when the certificate expires. Without a certificate the build is unsigned and
the script says so. The FFmpeg DLLs are not re-signed.

This is not a release. The licences for redistribution are not settled (see THIRD_PARTY_NOTICES.md), so
do not publish the output. There is no MSI. Signing has not been exercised: this project has no
code-signing certificate.

## Linux packages

```
FFMPEG_DIR=<shared FFmpeg build> APPIMAGETOOL=<appimagetool> scripts/package-linux.sh
```

builds the binaries with an `$ORIGIN/../lib` rpath and writes to `dist/`:

| File | What it is |
|---|---|
| `yarumi-<v>-linux-x86_64.tar.gz` | portable folder: `bin/yarumi`, the FFmpeg `.so` files in `lib/`, desktop entry, icons, AppStream data, and `bin/yarumi-install` |
| `yarumi-<v>-x86_64.AppImage` | single file, when appimagetool is given |
| `yarumi_<v>_amd64.deb` | Debian / Ubuntu, into `/opt/yarumi` with `/usr/bin/yarumi` (needs `dpkg-deb`) |
| `yarumi-<v>-1.x86_64.rpm` | Fedora / openSUSE, same layout (needs `rpmbuild`; `packaging/rpm/yarumi.spec`) |

Arch Linux and Flatpak are built from the tar.gz: `packaging/arch/PKGBUILD` (`makepkg -si`, a `-bin`
package of the release tar.gz) and `packaging/flatpak/io.github.Yarumi_Creation.Yarumi.yml`
(`flatpak-builder`, freedesktop 24.08 runtime; copy the tar.gz next to it as `yarumi-linux.tar.gz`).

`bin/yarumi-install` installs the portable folder for your user, without root: into `~/.local/opt/yarumi`
with a menu entry, icon and `~/.local/bin/yarumi`; `yarumi-install --uninstall` removes exactly that
(menu entries pointing at other installs are left alone). Options as on Windows (`--help`).

The release build uses BtbN's FFmpeg 9.1 `linux64-gpl-shared` build on Ubuntu 22.04, so the binaries need
glibc 2.35 or newer. A Vulkan driver is needed for the GPU compositor.

## Release workflow

`.github/workflows/ci.yml` runs fmt, clippy, tests and a release build on Windows, Linux and macOS for
pushes to main and pull requests. `.github/workflows/package.yml` (run by hand, or by a `v*` tag) builds
every package and checks that each one installs and that the installed `yarumi --version` starts:

- Windows: the setup installs silently with shell integration, runs with only its own DLLs and
  uninstalls (folder, shortcut and Apps entry checked gone); the terminal installer does the same from the
  zip.
- Linux (Ubuntu 22.04): the terminal installer from the tar.gz, the AppImage, and the .deb through apt.
- The .rpm in a Fedora container, the Arch package built with makepkg and installed with pacman in an
  Arch container, and the Flatpak bundle built with flatpak-builder and run with `flatpak run`.

A tag then makes a **draft** release with every file, `SHA256SUMS` and the notes in
`docs/releases/<tag>.md`. Publishing is left to a person because the licences are not settled.

## macOS test build

```
scripts/package-macos.sh     # dist/Yarumi.app and a zip
```

The macOS script copies the FFmpeg dylibs the binary links, plus every non-system library they need, into
`Contents/Frameworks` and rewrites the references to `@rpath`. It signs ad hoc unless
`YARUMI_MAC_SIGN_IDENTITY` names a Developer ID identity. Notarizing is left to you. It runs `--version`
from the finished bundle. **It has not been run on macOS yet**: it was written on Windows and only
syntax-checked.
