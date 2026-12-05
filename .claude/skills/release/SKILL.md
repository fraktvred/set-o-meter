---
name: release
description: How Set-o-meter releases are built and cut (the build workflow, PyInstaller spec, version bump, DMG, signing, AppImage) and how the app icons and DMG background were made. Use only when the user asks for a release, when changing .github/workflows/build.yml or anything in packaging/, or when remaking the icons.
---

# Releases

`.github/workflows/build.yml` builds on a pushed `v*` tag and makes a GitHub Release with generated notes under an
install text; a manual run (Actions tab) builds artifacts only. Only when the user asks for a release. To release: bump
`version` in `pyproject.toml`, run `uv lock` (the lock records the project's version and CI syncs `--locked`), add a
`## <version> (<date>)` section to `CHANGELOG.md` (a tag build fails without one; the release job puts it above the
install text, and GitHub shows its line breaks as written, so one line per entry, in plain words for DJs), run the
checks, commit. The user pushes and tags `v<version>`; agents never push, tag or release. The tag must match the
version or the build stops.

Decided by the user on 2026-12-04, modelled on Fraktvlizer's release: first release 1.0.0; macOS **Apple Silicon only**
(numpy has no universal2 wheel, so Intel would need a second, untested build on GitHub's Intel runners, which are being
retired); Windows as a zip of the app folder; Linux as an AppImage and a tar.gz. Windows and Linux ship untested by hand
and the release notes and README say so.

## The build

- **PyInstaller** (`packaging/set-o-meter.spec`, the `build` dependency group: `uv sync --group build`, then
  `uv run pyinstaller --noconfirm packaging/set-o-meter.spec`). pywebview's docs suggest py2app on macOS; PyInstaller
  worked there too, so one tool covers all three systems. A folder build, not one file (that unpacks itself at every
  start). `packaging/launch.py` is the entry script. The page and fonts come in through `collect_data_files`.
- **`--check`** (hidden flag, `app.self_check`): the frozen app imports what is otherwise loaded lazily (pyrekordbox,
  sqlcipher3, the pywebview backend for the system) and checks the page is there, then exits. Every CI build runs it,
  and the AppImage runs it again. It caught, on its first Linux run, a build host without `libglib`, where PySide6 could
  not load. On Windows the exe is windowed, so the step waits with `Start-Process` and has a 2 min timeout in case a
  crash opens a dialog.
- **Linux:** PyInstaller copies the system libraries Qt links against, so the runner installs them first (the apt list
  in the workflow). Built on ubuntu-22.04 so the glibc it needs is old. The spec excludes QtQml / QtQuick /
  QtQuickWidgets / QtDataVisualization, which pulled in Qt's whole QML tree; still ~530 MB unpacked, a ~205 MB
  AppImage, mostly `libQt6WebEngineCore` (196 MB). appimagetool and the type2 runtime are pinned by URL + SHA-256
  (the same versions as Fraktvlizer). `ubuntu:22.04` in Docker (`--platform linux/amd64`) reproduces the Linux job on a
  Mac: copy the repo into the container rather than building in the mounted checkout, or its `.venv` replaces yours.
- **macOS:** `BUNDLE` in the spec makes `Set-o-meter.app` (bundle id `com.fraktvred.set-o-meter`, fixed: macOS ties the
  folder permissions to it), with the folder-access texts in Info.plist. `packaging/macos/make-dmg.sh` re-signs it
  inside out (each `.so` / `.dylib` in Frameworks, the program, the bundle; never `--deep`), then dmgbuild
  (pinned 1.6.7+, as in Fraktvlizer) makes the DMG. The `.icns` PyInstaller converts is named by a hash, so the script
  reads it from Info.plist.

## Licences in the builds

Every build carries `LICENSE` and `THIRD-PARTY-LICENSES.txt` (beside the program; on macOS in the app's Resources,
added before `make-dmg.sh` signs). `packaging/third_party_licenses.py` writes the latter from the build environment:
Python's licence, then every runtime dependency of set-o-meter for that system (walked from the package metadata, so
build and dev tools stay out) with its licence files, or the licence its metadata names when it ships none. PySide6's
wheels ship no text, so on Linux the LGPL v3 and GPL v3 (`packaging/licenses/`, from gnu.org) are appended, and the
file's head says how to swap in another Qt (its libraries are separate files in `_internal/PySide6/Qt`, which keeps
the LGPL's relinking right). Not covered: the notices of Chromium's own parts inside Qt WebEngine.

## Signing

No Apple Developer account, so no notarisation: Gatekeeper asks once (Open Anyway, said on the DMG background, the
release notes and the README), and `packaging/macos/install.sh` (the curl one-liner) installs with no question, since
curl sets no quarantine mark. The app is signed with Fraktvred's self-made certificate, the same one as Fraktvlizer's,
from the repo secrets `MACOS_CERTIFICATE` (the `.p12`, base64) and `MACOS_CERTIFICATE_PASSWORD`; ad hoc without them
(a warning in the run). A stable certificate keeps macOS's Documents / Desktop / Downloads / drive permissions across
updates. No hardened runtime, no timestamp (both only matter for notarisation). The DMG itself stays unsigned: a
browser-downloaded DMG signed with an untrusted certificate would not open at all.

## Icons and the DMG background

- `packaging/icon.png` (fills the square: the Windows exe, the AppImage) and `packaging/icon-macos.png` (Apple's
  template, the logo's 824 px rounded square in 1024, with a shadow) are rendered from `.github/readme/logo.svg` by
  `packaging/make-icons.sh` (headless Chrome). PyInstaller turns them into `.ico` / `.icns` with Pillow.
- `packaging/macos/background.html` is the DMG window in the app's look (the uppercase strip, the set-end line as the
  drag hint, the first-open steps behind a timing note's orange dot), rendered by `make-background.sh` into the
  committed `background.tiff`. Its geometry is Fraktvlizer's (640 × 432 window, 400 under macOS 26's title bar, icon
  centres 160,180 and 480,180); the light tags under the icon names are 90 px wide for "Set-o-meter" and
  "Applications". Check a change by mounting a DMG and capturing only its Finder window (`screencapture -l <id>`, the
  id from `CGWindowListCopyWindowInfo`, owner Finder, name Set-o-meter), never the whole screen.
