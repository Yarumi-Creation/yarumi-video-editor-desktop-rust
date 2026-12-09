#!/usr/bin/env bash
# Builds Yarumi in release mode and assembles a portable folder plus a .tar.gz in dist/ for testing on
# Linux machines without a development setup.
#
# FFmpeg: with FFMPEG_DIR set to a shared FFmpeg build, its lib/*.so* are bundled in lib/ and the
# `yarumi` launcher puts them first on LD_LIBRARY_PATH. Without FFMPEG_DIR the bundle uses the system's
# FFmpeg libraries (libavcodec etc. of the version Yarumi was built against must be installed).
# Other libraries (fontconfig, xkbcommon, wayland or X11, ALSA, GTK for file dialogs) come from the system.
#
# Not verified on Linux by the author of this script; run it there and check the `--version` step passes.
# Not a release: the licences for distribution are not settled (THIRD_PARTY_NOTICES.md).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"
arch="$(uname -m)"
name="yarumi-$version-linux-$arch"
out="$root/dist/$name"

cargo build -p yarumi --release --manifest-path "$root/Cargo.toml"

rm -rf "$out"
mkdir -p "$out/bin" "$out/lib" "$out/licenses" "$out/share/applications" "$out/share/icons/hicolor/256x256/apps"
cp "$root/target/release/yarumi" "$out/bin/yarumi"
if [ -n "${FFMPEG_DIR:-}" ]; then
    shopt -s nullglob
    libs=("$FFMPEG_DIR"/lib/lib{avcodec,avformat,avutil,avfilter,avdevice,swscale,swresample,postproc}.so*)
    [ ${#libs[@]} -gt 0 ] || { echo "No FFmpeg .so files in $FFMPEG_DIR/lib" >&2; exit 1; }
    cp -a "${libs[@]}" "$out/lib/"
    [ -f "$FFMPEG_DIR/LICENSE" ] && cp "$FFMPEG_DIR/LICENSE" "$out/licenses/FFmpeg-LICENSE.txt"
    ffmpeg_note="bundled from $FFMPEG_DIR"
else
    ffmpeg_note="the system's FFmpeg libraries"
fi
cp "$root"/{README.md,CHANGELOG.md,THIRD_PARTY_NOTICES.md} "$out/"
cp "$root/assets/icons/yarumi.png" "$out/share/icons/hicolor/256x256/apps/yarumi.png"
echo "$version" > "$out/version.txt"

cat > "$out/yarumi" <<'EOF'
#!/bin/sh
# Starts Yarumi with the bundled libraries first.
here="$(dirname "$(readlink -f "$0")")"
LD_LIBRARY_PATH="$here/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" exec "$here/bin/yarumi" "$@"
EOF
chmod +x "$out/yarumi" "$out/bin/yarumi"

cat > "$out/share/applications/yarumi.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Yarumi
Comment=Native non-linear video editor
Exec=yarumi %F
Icon=yarumi
Categories=AudioVideo;Video;AudioVideoEditing;
Terminal=false
EOF

cat > "$out/install.sh" <<'EOF'
#!/bin/sh
# Per-user install: copies this folder to ~/.local/opt/yarumi, links ~/.local/bin/yarumi and adds the menu entry.
set -e
here="$(dirname "$(readlink -f "$0")")"
dest="$HOME/.local/opt/yarumi"
mkdir -p "$dest" "$HOME/.local/bin" "${XDG_DATA_HOME:-$HOME/.local/share}/applications" \
    "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
cp -a "$here"/. "$dest"/
ln -sf "$dest/yarumi" "$HOME/.local/bin/yarumi"
cp "$here/share/applications/yarumi.desktop" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/"
cp "$here/share/icons/hicolor/256x256/apps/yarumi.png" "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/"
echo "Installed to $dest; run 'yarumi' (with ~/.local/bin on PATH) or use the application menu."
EOF
cat > "$out/uninstall.sh" <<'EOF'
#!/bin/sh
# Removes what install.sh added. Projects, settings and renders in your own folders are left alone.
set -e
data="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -rf "$HOME/.local/opt/yarumi"
rm -f "$HOME/.local/bin/yarumi" "$data/applications/yarumi.desktop" "$data/icons/hicolor/256x256/apps/yarumi.png"
echo "Yarumi removed."
EOF
chmod +x "$out/install.sh" "$out/uninstall.sh"

cat > "$out/BUILD-NOTE.txt" <<EOF
Yarumi $version - portable test build, NOT a release.
Run ./yarumi from here, or install it for your user with ./install.sh.
Licences for redistribution are not settled; see THIRD_PARTY_NOTICES.md.
FFmpeg: $ffmpeg_note.
Manim Studio needs Python with Manim (pick the interpreter in Manim Studio, or let it set up its own).
EOF

# The bundle must start with its own libraries: check --version through the launcher.
"$out/yarumi" --version

tar -C "$root/dist" -czf "$out.tar.gz" "$name"
echo "Wrote $out and $out.tar.gz"
echo "Portable test build only: licences for redistribution are not settled (THIRD_PARTY_NOTICES.md)." >&2
