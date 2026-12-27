#!/bin/sh
# Starts the programs shipped for "From the web..." from the folder given, such as /opt/yarumi/lib/tools.
set -eu
for t in "yt-dlp --version" "deno --version" "ffmpeg -version" "ffprobe -version"; do
    says="$(env -u LD_LIBRARY_PATH "$1"/$t)"
    echo "${t%% *}: $(echo "$says" | head -n1)"
done
