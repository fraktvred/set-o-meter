#!/bin/sh
# Signs PyInstaller's Set-o-meter.app and puts it into a drag-to-Applications DMG.
#
#   make-dmg.sh <Set-o-meter.app> <out.dmg>
#
# SIGN_IDENTITY names the code-signing certificate (its SHA-1) in a keychain on the search list; without it everything
# is signed ad hoc. The project's certificate is self-made, so Gatekeeper still asks once at the first open, but
# macOS keeps the app's folder and drive permissions across updates, which it does not for an ad-hoc signed app. No
# hardened runtime and no timestamp: both only matter for notarisation, which needs an Apple Developer account.
# DMGBUILD is the dmgbuild program to run (default: dmgbuild on the PATH).
set -eu

app=$1
out=$2
identity=${SIGN_IDENTITY:--}
here=$(cd "$(dirname "$0")" && pwd)

# inside out: every library before the program, the program before the bundle (never --deep, which signs nested code
# its own way). PyInstaller keeps libraries in Frameworks; Resources holds only data.
find "$app/Contents/Frameworks" -type f \( -name '*.so' -o -name '*.dylib' \) -print0 |
  xargs -0 codesign --force --timestamp=none --sign "$identity"
codesign --force --timestamp=none --sign "$identity" "$app/Contents/MacOS/Set-o-meter"
codesign --force --timestamp=none --sign "$identity" --identifier com.fraktvred.set-o-meter "$app"
codesign --verify --strict --verbose=1 "$app"

rm -f "$out"
# PyInstaller names the .icns it converts from the PNG by a hash
icon="$app/Contents/Resources/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIconFile' "$app/Contents/Info.plist")"
"${DMGBUILD:-dmgbuild}" -s "$here/dmg-settings.py" -D app="$app" -D icon="$icon" \
  -D background="$here/background.tiff" Set-o-meter "$out"
# The DMG itself stays unsigned: Gatekeeper refuses to open a downloaded image signed by a certificate it does not
# trust, while an unsigned one mounts and leaves the question to the app.
