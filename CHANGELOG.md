# Changelog

Each release's section here becomes the top of its GitHub release notes, which show every line break as written:
keep each entry on one line.

## 2.0.0 (unreleased)

- **Rebuilt in Rust.** Same screens, same numbers, same settings: your playlists, set-end lines and choices carry over from 1.x untouched.
- **A much smaller download.** The Mac DMG is 8 MB.
- On macOS 26 the title bar has the new look, with the title on the left.
- On Linux the window now draws with the system's own web engine: the `.tar.gz` needs WebKitGTK 4.1 installed (the AppImage brings what it needs).
- Set-o-meter is now licensed under the GPL 3.0 (1.x was MIT), as the library that reads rekordbox's database is.

## 1.1.0 (2026-12-05)

- **Always on top.** A pin at the right end of the top bar, or the switch in Settings, keeps Set-o-meter above your DJ software, so the set length stays in view while you build the playlist.
- **Live updates.** Edits in your DJ software now show within about a second, even while Set-o-meter is in the background. Before, edits made in rekordbox (and other programs that save to a database) only showed once you clicked back into Set-o-meter.
- A library on a network or USB drive is still checked every 30 seconds, so the faster updates cost nothing there.

## 1.0.0 (2026-12-04)

First release.
