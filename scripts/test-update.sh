#!/usr/bin/env bash
# Updates the per-user install in ~/.local/opt/yarumi through its own buttons, on a virtual display, from a
# package served on this computer (CI; needs Xvfb, xdotool, xwininfo, imagemagick and python3):
#   scripts/test-update.sh dist/yarumi-<v>-linux-x86_64.tar.gz
set -euo pipefail

dir="$HOME/.local/opt/yarumi"
log="$(mktemp)"
python3 "$(dirname "$0")/fake-release.py" 9.0.0 "$1" > "$log" 2>&1 & server=$!
export DISPLAY=:98 LIBGL_ALWAYS_SOFTWARE=1 YARUMI_REPO_URL=http://127.0.0.1:8765
Xvfb :98 -screen 0 1920x1080x24 & display=$!
trap 'import -window root update.png || true; pkill -f "^$dir/bin/yarumi" || true; kill $server $display' EXIT
timeout 30 sh -c "until grep -q http '$log'; do sleep 1; done"
echo stale > "$dir/stale"

"$dir/bin/yarumi" & app=$!
sleep 12

# The button sits near the right edge of the centred, 520 px wide Home column; its height varies.
press() {
    geometry="$(xwininfo -root -tree | grep -i '"yarumi"' | head -n1)"
    width="$(sed -E 's/.* ([0-9]+)x[0-9]+\+.*/\1/' <<< "$geometry")"
    for y in $(seq 150 12 700); do
        xdotool mousemove $((width / 2 + 215)) "$y" click 1
        sleep 0.1
        if eval "$1"; then return 0; fi
    done
    echo "no reaction to any click: $1"
    cat "$log"
    return 1
}
xwininfo -root -tree
press "grep -q SHA256SUMS '$log'"
echo "pressed Update now"
sleep 15
press "sleep 0.4; ! kill -0 $app 2>/dev/null"
echo "pressed Restart to update"

for _ in $(seq 60); do
    if [ ! -e "$dir/stale" ] && pgrep -f "^$dir/bin/yarumi" > /dev/null; then
        echo "Updated and opened again"
        exit 0
    fi
    sleep 1
done
echo "the install was not replaced, or Yarumi did not open again"
exit 1
