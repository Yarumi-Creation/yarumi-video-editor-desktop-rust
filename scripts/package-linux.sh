#!/usr/bin/env bash
# Builds Yarumi for Linux and packages it in dist/:
#   yarumi-<v>-linux-x86_64.tar.gz    portable folder with the terminal installer (bin/yarumi-install)
#   yarumi-<v>-x86_64.AppImage        when appimagetool is on PATH (or APPIMAGETOOL names it)
#   yarumi_<v>_amd64.deb              when dpkg-deb is available
#   yarumi-<v>-1.x86_64.rpm           when rpmbuild is available
# The Arch package (packaging/arch/PKGBUILD) and the Flatpak (packaging/flatpak) are built from the
# tar.gz by their own tools; see .github/workflows/package.yml.
#
# FFmpeg: FFMPEG_DIR must point at a shared FFmpeg build (the release uses BtbN's linux64-gpl-shared
# build); its lib*.so* go into lib/ and the binaries find them through an $ORIGIN/../lib rpath.
# xkbcommon is bundled too (needs patchelf). Other libraries (glibc, fontconfig, freetype, Wayland/X11, ALSA,
# Vulkan) come from the system.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"
id=io.github.Yarumi_Creation.Yarumi
name="yarumi-$version-linux-x86_64"
dist="$root/dist"
out="$dist/$name"
[ -n "${FFMPEG_DIR:-}" ] || { echo "Set FFMPEG_DIR to a shared FFmpeg build" >&2; exit 1; }
[ "$(uname -m)" = x86_64 ] || { echo "Only x86_64 is packaged" >&2; exit 1; }

export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-rpath,\$ORIGIN/../lib"
cargo build --release --locked --manifest-path "$root/Cargo.toml" -p yarumi -p yarumi-installer \
    --bin yarumi --bin yarumi-install --bin yarumi-uninstall

# --- portable folder -------------------------------------------------------------------------------
rm -rf "$out"
mkdir -p "$out/bin" "$out/lib" "$out/share/applications" "$out/share/metainfo" "$out/share/doc/yarumi/licenses"
for b in yarumi yarumi-install yarumi-uninstall; do
    install -m755 "$root/target/release/$b" "$out/bin/$b"
    strip "$out/bin/$b"
done
shopt -s nullglob
libs=("$FFMPEG_DIR"/lib/lib{avcodec,avformat,avutil,avfilter,avdevice,swscale,swresample,postproc}.so*)
[ ${#libs[@]} -gt 0 ] || { echo "No FFmpeg .so files in $FFMPEG_DIR/lib" >&2; exit 1; }
cp -a "${libs[@]}" "$out/lib/"
# Without libxkbcommon-x11 the window cannot open on X11, and minimal systems lack it.
for l in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
    src="$(ldconfig -p | awk -v l="$l" '$1 == l && /x86-64/ { print $NF; exit }')"
    [ -n "$src" ] || { echo "$l not found (install libxkbcommon-x11-0)" >&2; exit 1; }
    install -m644 "$src" "$out/lib/$l"
    patchelf --set-rpath '$ORIGIN' "$out/lib/$l"
done
# yt-dlp and Deno for "From the web...", at the versions and checksums in packaging/web-tools.txt, and the
# ffmpeg programs yt-dlp calls. Stripping would destroy yt-dlp and Deno, which carry data after the program.
cache="$root/target/web-tools"
mkdir -p "$out/lib/tools" "$cache"
for p in ffmpeg ffprobe; do
    install -m755 "$FFMPEG_DIR/bin/$p" "$out/lib/tools/$p"
    patchelf --set-rpath '$ORIGIN/..' "$out/lib/tools/$p"
done
while read -r tool toolversion system sum url; do
    [ "$system" = linux ] && [ "$tool" != "#" ] || continue
    file="$cache/$toolversion-${url##*/}"
    [ -f "$file" ] || curl -fsSL -o "$file" "$url"
    echo "$sum  $file" | sha256sum -c - || { rm "$file"; exit 1; }
    case "$file" in
        *.zip) unzip -qo "$file" -d "$out/lib/tools" ;;
        *) install -m755 "$file" "$out/lib/tools/$tool" ;;
    esac
done < "$root/packaging/web-tools.txt"
chmod 755 "$out"/lib/tools/*
cp "$root"/packaging/licenses/* "$out/share/doc/yarumi/licenses/"
for f in LICENSE LICENSE.txt COPYING.GPLv3; do
    [ -f "$FFMPEG_DIR/$f" ] && cp "$FFMPEG_DIR/$f" "$out/share/doc/yarumi/licenses/FFmpeg-$f"
done
cp "$root"/{LICENSE,README.md,CHANGELOG.md,THIRD_PARTY_NOTICES.md} "$out/share/doc/yarumi/"
cp "$root/packaging/linux/$id.desktop" "$out/share/applications/"
cp "$root/packaging/linux/$id.metainfo.xml" "$out/share/metainfo/"
install -Dm644 "$root/assets/icons/yarumi.png" "$out/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 "$root/assets/icons/yarumi-512.png" "$out/share/icons/hicolor/512x512/apps/$id.png"
cat > "$out/README-LINUX.txt" <<EOF
Yarumi $version for Linux (x86_64)

Run it from here:            ./bin/yarumi
Install it for your user:    ./bin/yarumi-install          (--help for options; no root needed)
Remove that install:         yarumi-install --uninstall   (or ~/.local/opt/yarumi/bin/yarumi-uninstall)

Needs a Vulkan driver (Mesa or your GPU vendor's) for the GPU compositor.
Manim Studio needs Python; Yarumi can set up its own Manim environment.
Licences: Yarumi's code is MIT; this package as a whole is GPL-3.0 because of FFmpeg.
See share/doc/yarumi/THIRD_PARTY_NOTICES.md.
EOF

# The bundle must start with its own libraries.
env -u LD_LIBRARY_PATH "$out/bin/yarumi" --version
"$out/bin/yarumi-install" --version
sh "$root/scripts/test-web-tools.sh" "$out/lib/tools"

tar -C "$dist" -czf "$out.tar.gz" "$name"
echo "Wrote $out.tar.gz"

# --- system layout shared by the .deb and .rpm: /opt/yarumi plus /usr/bin and /usr/share ------------
sys="$dist/sysroot"
rm -rf "$sys"
mkdir -p "$sys/opt/yarumi" "$sys/usr/bin" "$sys/usr/share"
cp -a "$out/bin" "$out/lib" "$sys/opt/yarumi/"
# The per-user installer belongs to the portable folder, not to a system package.
rm "$sys/opt/yarumi/bin/yarumi-install" "$sys/opt/yarumi/bin/yarumi-uninstall"
ln -s /opt/yarumi/bin/yarumi "$sys/usr/bin/yarumi"
cp -a "$out/share/." "$sys/usr/share/"

# --- .deb ------------------------------------------------------------------------------------------
if command -v dpkg-deb >/dev/null; then
    deb="$dist/debroot"
    rm -rf "$deb"
    cp -a "$sys" "$deb"
    mkdir -p "$deb/DEBIAN"
    cat > "$deb/DEBIAN/control" <<EOF
Package: yarumi
Version: $version
Architecture: amd64
Maintainer: Yarumi Creation <noreply@github.com>
Installed-Size: $(du -sk "$sys" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libfreetype6, libasound2t64 | libasound2, libx11-6, libx11-xcb1, libxcursor1, libxi6, libwayland-client0
Recommends: libvulkan1, mesa-vulkan-drivers, libva2, libva-drm2, libva-x11-2
Suggests: python3
Section: video
Priority: optional
Homepage: https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust
Description: native non-linear video editor
 Multi-track timeline, GPU compositor, colour tools, masks, titles, multicam,
 audio mixer, subtitles with local transcription, Manim animations and FFmpeg export.
EOF
    dpkg-deb --root-owner-group --build "$deb" "$dist/yarumi_${version}_amd64.deb"
    rm -rf "$deb"
fi

# --- .rpm ------------------------------------------------------------------------------------------
if command -v rpmbuild >/dev/null; then
    top="$dist/rpmbuild"
    rm -rf "$top"
    mkdir -p "$top/SPECS"
    sed -e "s|@VERSION@|$version|" -e "s|@ROOT@|$sys|" "$root/packaging/rpm/yarumi.spec" > "$top/SPECS/yarumi.spec"
    rpmbuild -bb --define "_topdir $top" "$top/SPECS/yarumi.spec"
    cp "$top"/RPMS/x86_64/*.rpm "$dist/"
    rm -rf "$top"
fi

# --- AppImage --------------------------------------------------------------------------------------
tool="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -n "$tool" ]; then
    app="$dist/Yarumi.AppDir"
    rm -rf "$app"
    mkdir -p "$app/usr"
    cp -a "$out/bin" "$out/lib" "$out/share" "$app/usr/"
    rm "$app/usr/bin/yarumi-install" "$app/usr/bin/yarumi-uninstall"
    cp "$out/share/applications/$id.desktop" "$app/"
    cp "$root/assets/icons/yarumi.png" "$app/$id.png"
    cat > "$app/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/yarumi" "$@"
EOF
    chmod +x "$app/AppRun"
    ARCH=x86_64 "$tool" --no-appstream "$app" "$dist/yarumi-$version-x86_64.AppImage"
    rm -rf "$app"
fi

rm -rf "$sys" "$out"
ls -l "$dist"
