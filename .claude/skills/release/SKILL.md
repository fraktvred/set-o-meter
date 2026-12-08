---
name: release
description: How Set-o-meter releases are built and cut (the build workflow, cargo tauri build, version bump, DMG, signing, AppImage, licences) and how the app icons and DMG background were made. Use only when the user asks for a release, when changing .github/workflows/build.yml, tauri.conf.json or anything in packaging/, or when remaking the icons.
---

# Releases

`.github/workflows/build.yml` builds on a pushed `v*` tag and makes a GitHub Release with generated notes under an
install text; a manual run (Actions tab, or `gh workflow run build.yml --ref <branch>`) builds artifacts only. Only
when the user asks for a release. To release: bump `version` in `Cargo.toml` (Tauri takes the app's version from it;
`tauri.conf.json` names none), run `cargo check` so `Cargo.lock` records it (CI builds `--locked`), add a
`## <version> (<date>)` section to `CHANGELOG.md` (a tag build fails without one; the release job puts it above the
install text, and GitHub shows its line breaks as written, so one line per entry, in plain words for DJs), run the
checks, commit. The user pushes and tags `v<version>`; agents never push, tag or release. The tag must match the
version or the build stops.

Decided by the user on 2026-12-04, modelled on Fraktvlizer's release: macOS **Apple Silicon only**; Windows as a zip
of the program; Linux as an AppImage and a tar.gz. Windows and Linux ship untested by hand and the release notes and
README say so. From 2.0 the app is the Rust build (GPL-3.0-only, because rbox is).

## The build

- **`cargo tauri build`** (tauri-cli pinned to the Tauri release in `Cargo.toml`, 2.13.0) builds the release program
  with the page embedded, and on macOS the `.app` (`--bundles app`), on Linux the AppImage (`--bundles appimage`); on
  Windows `--no-bundle`, as the zip holds only the exe. `mainBinaryName` makes the program `Set-o-meter` everywhere
  (`install.sh` and `make-dmg.sh` look for that name). A release on Windows is a windowed program
  (`windows_subsystem`), so it opens no console. A plain `cargo build --release` also embeds the page, but only the
  CLI's build is a release one.
- **`--check`** (hidden flag, `self_check` in `src/main.rs`): opens an in-memory SQLCipher database with a key (the
  crypto library is linked) and finds `index.html` among the embedded files, then exits; no window opens. Every CI
  build runs it, and the AppImage runs it again. On Windows the exe is windowed, so the step waits with
  `Start-Process` and has a 2 min timeout in case a crash opens a dialog.
- **rbox's vendored OpenSSL** is built from source on every system; on Windows it uses the runner's Perl. Nothing to
  install.
- **Linux:** built on ubuntu-22.04 so the glibc the program needs is old. The runner installs WebKitGTK 4.1, GTK and
  librsvg to build against, plus patchelf, file and xdg-utils for Tauri's AppImage bundler, which copies WebKitGTK
  and its libraries into the AppImage. The tar.gz holds the bare program and needs WebKitGTK 4.1 installed (the
  release notes say so).
- **macOS:** Tauri makes `Set-o-meter.app` (bundle id `com.fraktvred.set-o-meter`, fixed: macOS ties the folder
  permissions to it); `Info.plist` at the repo root is merged into the app's (the display name and the folder-access
  texts). `packaging/macos/make-dmg.sh` re-signs it inside out (the program, then the bundle; never `--deep`), then
  dmgbuild (pinned 1.6.7+, as in Fraktvlizer) makes the DMG. 2.0.0 measured 20 MB for the app, 8 MB for the DMG.

## Licences in the builds

Every build carries `LICENSE` and `THIRD-PARTY-LICENSES.txt` (beside the program; on macOS in the app's Resources,
added before `make-dmg.sh` signs; in the AppImage through the resources of `packaging/tauri-appimage.json`, passed with
`--config` only to the Linux release build, so the file is written before it; a `tauri.linux.conf.json` would be read
by every cargo build on Linux and fail without the file). `packaging/third-party-licenses.sh` writes it on the system the build is for: cargo-about
(`packaging/about.toml`, `about.hbs`) lists every crate of that system's program grouped by licence text, build and
dev dependencies left out; then the texts of what is compiled in without being a crate of its own: SQLCipher (from
`libsqlite3-sys`), OpenSSL (from `openssl-src`, a build dependency), and the fonts' OFL. On Linux it adds the
AppImage's notice (WebKitGTK, GTK and their libraries from Ubuntu 22.04, separate files in `usr/lib`, so they can be
swapped) and the LGPL 2.1 and 2 from the runner's `/usr/share/common-licenses`. A crate under a licence missing from
`about.toml`'s `accepted` list fails the build: check it is fine to ship under the GPL 3 before adding it. Not covered:
each Ubuntu library's own copyright file (the notice points to them).

## Signing

No Apple Developer account, so no notarisation: Gatekeeper asks once (Open Anyway, said on the DMG background, the
release notes and the README), and `packaging/macos/install.sh` (the curl one-liner) installs with no question, since
curl sets no quarantine mark. The app is signed with Fraktvred's self-made certificate, the same one as Fraktvlizer's,
from the repo secrets `MACOS_CERTIFICATE` (the `.p12`, base64) and `MACOS_CERTIFICATE_PASSWORD`; ad hoc without them
(a warning in the run). Tauri signs ad hoc when it bundles; `make-dmg.sh` signs again with the certificate. A stable
certificate keeps macOS's Documents / Desktop / Downloads / drive permissions across updates. No hardened runtime, no
timestamp (both only matter for notarisation). The DMG itself stays unsigned: a browser-downloaded DMG signed with an
untrusted certificate would not open at all.

## Icons and the DMG background

- `packaging/icon.png` (fills the square: the Windows exe, the AppImage) and `packaging/icon-macos.png` (Apple's
  template, the logo's 824 px rounded square in 1024, with a shadow) are rendered from `.github/readme/logo.svg` by
  `packaging/make-icons.sh` (headless Chrome). `icons/` holds what Tauri builds from: `cargo tauri icon
  packaging/icon.png` for the PNGs and `icon.ico`, and `icon.icns` from `packaging/icon-macos.png` the same way
  (copied in from a run into a scratch folder). Remake both after changing the logo.
- `packaging/macos/background.html` is the DMG window in the app's look (the uppercase strip, the set-end line as the
  drag hint, the first-open steps behind a timing note's orange dot), rendered by `make-background.sh` into the
  committed `background.tiff`. Its geometry is Fraktvlizer's (640 × 432 window, 400 under macOS 26's title bar, icon
  centres 160,180 and 480,180); the light tags under the icon names are 90 px wide for "Set-o-meter" and
  "Applications". Check a change by mounting a DMG and capturing only its Finder window (`screencapture -l <id>`, the
  id from `CGWindowListCopyWindowInfo`, owner Finder, name Set-o-meter), never the whole screen.
