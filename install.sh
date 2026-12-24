#!/bin/sh
# Installs Yarumi for the current user on Linux x86_64 (no root):
#   curl -fsSL https://raw.githubusercontent.com/Yarumi-Creation/yarumi-video-editor-desktop-rust/main/install.sh | sh
# Options go to the installer: ... | sh -s -- --dir ~/apps/yarumi
# YARUMI_VERSION=0.2.0 picks a version; the default is the latest release.
set -eu

fail() {
    echo "yarumi: $*" >&2
    exit 1
}

# In a function, so a download that is cut off runs nothing.
main() {
    repo=https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || fail "only Linux x86_64 is supported here"
    for tool in curl tar gzip sha256sum; do
        command -v "$tool" >/dev/null || fail "$tool is needed"
    done

    version="${YARUMI_VERSION:-}"
    if [ -z "$version" ]; then
        # /releases/latest redirects to /releases/tag/v<version>.
        latest="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$repo/releases/latest")"
        version="${latest##*/}"
    fi
    version="${version#v}"
    name="yarumi-$version-linux-x86_64"

    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    cd "$tmp"
    echo "Downloading Yarumi $version..."
    curl -fsSLO "$repo/releases/download/v$version/SHA256SUMS" || fail "no release $version"
    curl -fL --progress-bar -O "$repo/releases/download/v$version/$name.tar.gz"
    grep " $name.tar.gz\$" SHA256SUMS > sum || fail "no checksum for $name.tar.gz"
    sha256sum -c sum >/dev/null || fail "the download is damaged (wrong checksum)"
    tar -xzf "$name.tar.gz"
    cd "$OLDPWD"
    "$tmp/$name/bin/yarumi-install" -y "$@"
}

main "$@"
