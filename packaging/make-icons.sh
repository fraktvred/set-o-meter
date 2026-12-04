#!/bin/sh
# Renders the logo (.github/readme/logo.svg) into the app icons, 1024 px with see-through corners: icon.png fills the
# square (the Windows .exe, Linux), icon-macos.png sits in Apple's template (the logo's 824 px rounded square in 1024,
# with a shadow). Needs Google Chrome. Run after changing the logo and commit both PNGs; the release builds use them
# as they are, and PyInstaller turns them into .ico / .icns.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
logo="$here/../.github/readme/logo.svg"
chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

render() { # <viewBox> <css for the picture> <out.png>
  sed "s/viewBox=\"[^\"]*\"/viewBox=\"$1\"/; s/width=\"256\" height=\"256\"/width=\"1024\" height=\"1024\"/" \
    "$logo" > "$work/logo.svg"
  printf '<html><body style="margin:0;background:transparent"><img src="logo.svg" style="display:block;%s"></body></html>' \
    "$2" > "$work/icon.html"
  "$chrome" --headless=new --disable-gpu --hide-scrollbars --default-background-color=00000000 \
    --allow-file-access-from-files --window-size=1024,1024 --screenshot="$3" "file://$work/icon.html" 2>/dev/null
}

render "100 100 824 824" "" "$here/icon.png"
render "0 0 1024 1024" "filter:drop-shadow(0 10px 10px rgba(0,0,0,.3))" "$here/icon-macos.png"
