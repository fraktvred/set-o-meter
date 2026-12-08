<div align="center">

<h1><img src=".github/readme/logo.png" width="112" alt="Set-o-meter icon"><br>Set-o-meter</h1>

**How long does your playlist play as a mixed set?**

Reads your DJ library and times the playlist with every transition overlapped, straight from your cues.

[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue?style=flat-square)](LICENSE)
[![Platforms](https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-555?style=flat-square)](#-download)
[![Rust](https://img.shields.io/badge/rust-Tauri%202-470ff4?style=flat-square&logo=rust&logoColor=white)](https://tauri.app)
[![Tests](https://img.shields.io/github/actions/workflow/status/fraktvred/set-o-meter/test.yml?style=flat-square&label=tests)](https://github.com/fraktvred/set-o-meter/actions/workflows/test.yml)

[Features](#-features) · [Download](#-download) · [How a set is timed](#%EF%B8%8F-how-a-set-is-timed) · [Run from source](#%EF%B8%8F-run-from-source) · [FAQ](#-faq)

</div>

<table>
<tr>
<td width="33%" align="center"><img src=".github/readme/app.png" alt="Set-o-meter timing a 24-track playlist: 1:11:56 for the 12 tracks above the set-end line"><br><sub>The set</sub></td>
<td width="33%" align="center"><img src=".github/readme/setup.png" alt="Setup asking how you mark your mixes: fade cues, start and end cues, or no cues"><br><sub>Setup</sub></td>
<td width="33%" align="center"><img src=".github/readme/settings.png" alt="Settings: the library, which cues mark the fades, and tempo"><br><sub>Settings</sub></td>
</tr>
</table>

## ✨ Features

<table>
<tr>
<td width="50%">🎧 <b>Your library</b><br>rekordbox 6/7, rekordbox XML, Serato, Traktor, Engine DJ and Mixxx. Read only, never written</td>
<td width="50%">⏱️ <b>Real set length</b><br>Each transition's overlap from your cues, with tempo set to original, a fixed BPM or a shift %</td>
</tr>
<tr>
<td>✂️ <b>Set-end line</b><br>Drag it to where the set stops; remembered per playlist</td>
<td>🎯 <b>Fill a set</b><br>Pick 60 minutes and see how many tracks that takes, and how many more you need</td>
</tr>
<tr>
<td>🔄 <b>Stays current</b><br>Edit cues in your DJ software and the numbers update, with the changed tracks marked</td>
<td>📋 <b>Copy tracklist</b><br>The set with start times, ready to paste</td>
</tr>
</table>

## 📦 Download

From the [latest release](https://github.com/fraktvred/set-o-meter/releases/latest):

| System | File |
|---|---|
| macOS (Apple Silicon) | `set-o-meter-<version>-macos-arm64.dmg`: drag Set-o-meter to Applications |
| Windows (x64) | `set-o-meter-<version>-windows-x64.zip`: unzip, run `Set-o-meter.exe` |
| Linux (x64) | `set-o-meter-<version>-linux-x64.AppImage`, or the `.tar.gz` (needs WebKitGTK 4.1 installed) |

The Mac app is not notarised, so the first open asks once: allow it under **System Settings › Privacy & Security › Open Anyway**. Or install from the terminal, with no question asked:

```sh
curl -fsSL https://raw.githubusercontent.com/fraktvred/set-o-meter/main/packaging/macos/install.sh | sh
```

The Windows and Linux builds pass the automated checks but haven't been tried by hand yet.

## ⏲️ How a set is timed

Each track has four points: fade in starts, fade in done, fade out starts, fade out done. Where one track fades out and the next fades in, they overlap by the shorter of the two fades, and the set is that much shorter. Pick in Setup where the points come from:

- **Fade cues:** four of your cues mark the four points.
- **Start and end cues:** two cues, plus one fade length in bars.
- **No cues:** whole tracks, plus one overlap length in bars.

A track whose cues are missing or out of order plays whole with short fades, and gets a dot that says why. Put a track titled `-----` in the playlist and the set ends there; or drag the line.

## 🛠️ Run from source

```sh
cargo run                   # your library (Rust, stable)
cargo run -- --demo         # an invented one
cargo test
cargo fmt && cargo clippy --all-targets
```

On Linux the window draws with the system's web engine: install WebKitGTK 4.1 first (on Debian and Ubuntu, `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev`). On Windows, building rekordbox's decryption library needs Perl (Strawberry Perl).

Built with AI agents, steered and tried by hand.

## ❓ FAQ

<details>
<summary><b>Is it free?</b></summary>

Yes. Set-o-meter is open source under the GPL 3.0 licence, with no paid tier and no account.
</details>

<details>
<summary><b>Can it break my library?</b></summary>

No. It only reads: databases are opened read-only, and nothing is ever written back.
</details>

<details>
<summary><b>Does it need the internet?</b></summary>

No. Everything, rekordbox's encrypted database included, is read on your computer.
</details>

<details>
<summary><b>Do I have to close my DJ software?</b></summary>

No. Leave it open: when it saves, Set-o-meter reads the playlist again.
</details>

<details>
<summary><b>Are memory cues used?</b></summary>

No, only hot cues (and the fade or intro/outro markers that Traktor and Mixxx have). Memory cues have no slot to name, and are more often bar markers than fade points.
</details>

<details>
<summary><b>What isn't read?</b></summary>

Serato smart crates and Ogg files, and Traktor smart playlists. rekordbox smart playlists are read but untested.
</details>

<details>
<summary><b>Where are my settings?</b></summary>

`state.json` in `~/Library/Application Support/Set-o-meter` (macOS), `%APPDATA%\Set-o-meter` (Windows) or `~/.config/Set-o-meter` (Linux).
</details>

## 📄 Licence

[GPL-3.0-only](LICENSE), from version 2.0; 1.x was released under MIT. The bundled fonts, Inter and Geist Mono, are
under the SIL Open Font License.

<div align="center"><sub>Made for our own nights by <a href="https://fraktvred.com">Fraktvred</a>.</sub></div>
