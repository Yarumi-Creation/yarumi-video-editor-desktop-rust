#!/usr/bin/env bash
# Builds Yarumi in release mode and assembles dist/Yarumi.app plus a .zip of it, for testing on Macs without
# a development setup.
#
# FFmpeg: the FFmpeg dylibs the binary links (Homebrew's or FFMPEG_DIR's) are copied into
# Contents/Frameworks together with every non-system library they pull in, and all references are rewritten
# to @rpath, so the app does not need Homebrew on the target Mac.
#
# Signing: without YARUMI_MAC_SIGN_IDENTITY the bundle is ad-hoc signed (required to run on Apple Silicon after
# install_name_tool), and Gatekeeper will refuse it on other Macs until it is opened via right-click > Open.
# With a "Developer ID Application: …" identity it is signed with the hardened runtime; notarizing
# (xcrun notarytool) is left to you because it needs your Apple account.
#
# Not verified on macOS by the author of this script; run it there and check the `--version` step passes.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"
app="$root/dist/Yarumi.app"
identity="${YARUMI_MAC_SIGN_IDENTITY:--}"

cargo build -p yarumi --release --manifest-path "$root/Cargo.toml"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
bin="$app/Contents/MacOS/yarumi"
cp "$root/target/release/yarumi" "$bin"
chmod u+w "$bin"

# Libraries outside the OS: everything otool lists that is not under /usr/lib or /System.
deps() { otool -L "$1" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/|@)' || true; }

# Copies every non-system dependency of a file into Frameworks, recursively, and points it at @rpath.
bundle() {
    local file="$1" dep name
    for dep in $(deps "$file"); do
        name="$(basename "$dep")"
        if [ ! -f "$app/Contents/Frameworks/$name" ]; then
            cp -L "$dep" "$app/Contents/Frameworks/$name"
            chmod u+w "$app/Contents/Frameworks/$name"
            install_name_tool -id "@rpath/$name" "$app/Contents/Frameworks/$name"
            bundle "$app/Contents/Frameworks/$name"
        fi
        install_name_tool -change "$dep" "@rpath/$name" "$file"
    done
}
bundle "$bin"
install_name_tool -add_rpath "@executable_path/../Frameworks" "$bin"

# Icon: an .icns made from assets/icons/yarumi.png when sips and iconutil are present.
icon_key=""
if command -v sips >/dev/null && command -v iconutil >/dev/null; then
    set_dir="$(mktemp -d)/yarumi.iconset"
    mkdir -p "$set_dir"
    # The source is 256 px, so the set stops there rather than upscaling.
    for s in 16 32 128; do
        sips -z $s $s "$root/assets/icons/yarumi.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
        sips -z $((s * 2)) $((s * 2)) "$root/assets/icons/yarumi.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
    done
    cp "$root/assets/icons/yarumi.png" "$set_dir/icon_256x256.png"
    iconutil -c icns "$set_dir" -o "$app/Contents/Resources/yarumi.icns"
    icon_key="<key>CFBundleIconFile</key><string>yarumi</string>"
fi

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Yarumi</string>
    <key>CFBundleDisplayName</key><string>Yarumi</string>
    <key>CFBundleIdentifier</key><string>${YARUMI_MAC_BUNDLE_ID:-local.yarumi.editor}</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleExecutable</key><string>yarumi</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>Yarumi records your voice when you press Record.</string>
    $icon_key
</dict>
</plist>
EOF

cp "$root"/{LICENSE,README.md,CHANGELOG.md,THIRD_PARTY_NOTICES.md} "$app/Contents/Resources/"
cat > "$app/Contents/Resources/BUILD-NOTE.txt" <<EOF
Yarumi $version - test build, NOT a release.
Licences: Yarumi's code is MIT; this package as a whole is GPL-3.0 because of FFmpeg. See THIRD_PARTY_NOTICES.md.
Manim Studio needs Python with Manim (pick the interpreter in Manim Studio, or let it set up its own).
EOF

# Sign the libraries first, then the app (codesign --deep is deprecated for this).
ts="--timestamp=none"
[ "$identity" = "-" ] || ts="--timestamp"
for lib in "$app"/Contents/Frameworks/*; do
    codesign --force --sign "$identity" "$ts" "$lib"
done
if [ "$identity" = "-" ]; then
    codesign --force --sign - "$app"
    echo "Ad-hoc signed: other Macs need right-click > Open the first time." >&2
else
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
    codesign --verify --strict --verbose=2 "$app"
fi

# The bundle must start with its own libraries only.
DYLD_LIBRARY_PATH="" DYLD_FALLBACK_LIBRARY_PATH="" "$bin" --version
if otool -L "$bin" "$app"/Contents/Frameworks/* | grep -E '^\s+/(opt|usr/local)/' ; then
    echo "Some references still point outside the bundle (listed above)" >&2
    exit 1
fi

(cd "$root/dist" && ditto -c -k --keepParent Yarumi.app "yarumi-$version-macos-$(uname -m).zip")
echo "Wrote $app and dist/yarumi-$version-macos-$(uname -m).zip"
echo "Test build only: nobody has used it by hand on macOS." >&2
