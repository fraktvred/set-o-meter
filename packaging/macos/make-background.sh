#!/bin/sh
# Renders background.html into background.tiff, the DMG window's background: 640 x 420 and its retina twin in one
# file, as Finder wants. Needs Google Chrome. Run after changing the page and commit the tiff; the release build uses
# it as it is.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for scale in 1 2; do
  "$chrome" --headless=new --disable-gpu --hide-scrollbars --allow-file-access-from-files \
    --window-size=640,420 --force-device-scale-factor=$scale \
    --screenshot="$work/background-$scale.png" "file://$here/background.html" 2>/dev/null
done
tiffutil -cathidpicheck "$work/background-1.png" "$work/background-2.png" -out "$here/background.tiff"
