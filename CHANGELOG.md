# Changelog

Each release's section here becomes the top of its GitHub release notes, which show every line break as written:
keep each entry on one line.

## 2.2.0 (2026-12-26)

- **End the set at your target.** Pick a set length and "End after track 16" moves the set-end line to the track that reaches it, using the real tracks in your playlist. Reset puts the line back.
- **Click a timing note** to jump to its track in the tracklist. A long list of notes now scrolls, so the tracklist stays in view.
- **A playlist that can't be read says so,** with the reason and a way on. Before, the last playlist's length could stay on screen under the new playlist's name.
- After an edit in your DJ software, the "Updated" note also names a removed track, or says that the order changed.
- Hover a track to see how long it mixes with the one before.
- With a fixed BPM, tracks without a BPM get a timing note: they play at their own tempo.
- Settings shows the version, with a link to the releases page.

## 2.1.0 (2026-12-10)

- **Key and BPM in the tracklist.** Each track shows its key and BPM from your DJ software, plus the BPM change from the track before. Green mixes smoothly, yellow is a stretch, red clashes, in tempo and in key (Camelot wheel). Hover a track to read the jump in words.
- In Settings, show keys as Camelot (8A) or musical names (Am), or turn the key and BPM columns off.
- **Drives menu.** "Drives", left of Settings, ejects a USB stick even while rekordbox still holds it, once nothing is being written to it (on Windows and Linux not yet tried by hand).
- Hovering a track's block in the bar shows when it plays in the set.
- Keys are checked on a real rekordbox library; for Traktor, Mixxx, Engine DJ and Serato they are read as those programs document them but not yet tried on a real library.

## 2.0.0 (2026-12-08)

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
