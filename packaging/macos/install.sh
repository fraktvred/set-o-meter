#!/bin/sh
# Installs (or updates) Set-o-meter on a Mac from the latest release, in one line:
#
#   curl -fsSL https://raw.githubusercontent.com/fraktvred/set-o-meter/main/packaging/macos/install.sh | sh
#
# A file curl downloads carries no quarantine mark, so the app opens without Gatekeeper's "could not verify" question
# that a browser download gets. An argument names another DMG (a URL, file:// for a local test);
# SET_O_METER_INSTALL_DIR another folder than /Applications. The body is one function called on the last line, so a
# download cut short runs nothing.

install_set_o_meter() {
  set -eu
  [ "$(uname -s)" = Darwin ] || { echo "This installer is for macOS." >&2; exit 1; }
  [ "$(uname -m)" = arm64 ] || { echo "Set-o-meter for Mac needs Apple Silicon (M1 or later)." >&2; exit 1; }
  target=${SET_O_METER_INSTALL_DIR:-/Applications}
  [ -w "$target" ] || { echo "Can't write to $target: run it with sudo, or as an admin user." >&2; exit 1; }
  if pgrep -xq Set-o-meter; then
    echo "Set-o-meter is running: quit it, then run this again." >&2
    exit 1
  fi

  dmg_url=${1:-}
  if [ -z "$dmg_url" ]; then
    # the latest release's page is .../releases/tag/v<version>: the redirect names it, no API needed
    latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/fraktvred/set-o-meter/releases/latest)
    tag=${latest##*/}
    dmg_url="https://github.com/fraktvred/set-o-meter/releases/download/$tag/set-o-meter-${tag#v}-macos-arm64.dmg"
  fi

  work=$(mktemp -d)
  mount="$work/mount"
  trap 'hdiutil detach "$mount" -quiet 2>/dev/null; rm -rf "$work"' EXIT
  echo "Downloading $dmg_url"
  curl -fL --progress-bar -o "$work/Set-o-meter.dmg" "$dmg_url"
  hdiutil attach "$work/Set-o-meter.dmg" -nobrowse -readonly -quiet -mountpoint "$mount"
  rm -rf "$target/Set-o-meter.app"
  ditto "$mount/Set-o-meter.app" "$target/Set-o-meter.app"
  echo "Installed $target/Set-o-meter.app. Open it from Applications or Launchpad."
}

install_set_o_meter "$@"
