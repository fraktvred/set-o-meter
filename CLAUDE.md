# CLAUDE.md

Set-o-meter: a free, open-source desktop app (macOS, Windows, Linux). It reads a DJ's library and shows how long a
playlist plays as a mixed set. This file is the project's decision record and is public, like the rest of the repo:
no personal details, no paths on any one machine, nothing about anyone's library.

The codebase is written and kept by agents. Write for the next agent, which arrives with an empty context: explicit
names, small functions, comments that say why. Record every non-obvious decision or gotcha here.

## Stack

- Rust (edition 2021), one package at the root: a library (`src/lib.rs`) plus the binary (`src/main.rs`), so the tests
  in `tests/` reach every module. Licence GPL-3.0-only, because rbox (the rekordbox reader) is.
- 2.0 is a port of the 1.x Python app (pywebview, in git history before the cutover). Module docs still name the
  Python file each one ports ("(watch.py)"); `settings.rs` and `line.rs` hold rules 1.x kept inside its `Api`.
- The UI is plain HTML, CSS and JS with no framework (`ui/`), unchanged from 1.x, in a Tauri 2 window. Rust answers a
  small API: libraries, playlists, read playlist, settings, the set-end line, a change check, copy tracklist, drives. `notify`
  watches the library. Inter and Geist Mono are bundled locally, never loaded from the web.
- Readers sit behind one interface (`readers/base.rs`) and return tracks with length, BPM, key, every cue and playlist
  order. **Readers never write to a library.**
- The checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
  (`.github/workflows/test.yml` runs them on macOS, Windows and Linux).

## The UI

- `api.rs` holds `Api`, the only thing the page calls. The page still calls `window.pywebview.api.<method>(...args)`:
  a shim in `main.rs` turns that into one Tauri command, `api`, which hands it to `api::dispatch` on a worker thread
  (on the main thread a read would freeze the window). The preview server goes through the same `dispatch`. Every
  number comes from `engine`; `ui/app.js` only formats and draws. Calls may run at once: all state sits behind one
  lock. A `view` takes about 1 ms, so a drag asks for each new set end; only the newest answer is drawn (`S.seq`).
- Answers are typed structs turned into JSON by `answer()`; their field order is the key order the golden replay
  checks (`tests/golden_api.rs` replays 432 calls the 1.x app answered on the demo library, numbers within 1e-9, and
  checks that "moving the line" leaves `tests/golden/state-1.1.0.json` byte for byte).
- Every read reopens the library: a long-lived session would keep its snapshot, so a reload would show old cues.
- `view` returns a start time for every row, not only those in the set: a row's start doesn't depend on where the set
  ends, so rows a drag pulls in show their times before the answer arrives.
- `ui/app.js` updates the DOM in place. The set-end line is one absolutely placed element that never moves in the DOM
  (moving or rebuilding it during a drag loses pointer capture); the row after it gets a top margin instead.
  `ROW` / `LINE` / `PAD` there must match `.row` / `.line` / `.tracks` in `app.css`.
- **Key, BPM and ± columns** (user, 2026-12-10, design variant B of the "Tracklist key and BPM jumps" canvas): each
  row shows its key, its library BPM and the BPM step in from the row above. Settings › "Key and BPM in the
  tracklist" (user, same day) turns the columns off (`showKeyBpm`; `.plain` restores the old grid) and picks the
  notation (`keyNotation`: Camelot "8A" or musical "Am"; Rust names keys with `Key::name`, so the hover text follows). The key and the step are coloured
  by the jump (`.smooth` / `.stretch` / `.clash`); rows past the set end keep key and BPM, uncoloured, with no step.
  The column heads (`#cols`) sit outside `.tracks`, so `PAD` and the line's geometry are untouched; to keep them over
  their columns, `.tracks` always shows its scrollbar gutter (`overflow-y:scroll`) and the three columns are px, not
  `ch` (the heads use another font). The row's hover text adds the length of the mix in (`mixIn`, user
  2026-12-26) and the jump in words; the bar's hover line kept its time
  span (variant B's mock-up had replaced it with the jump). The yellow is lemon (`#e6dc5a`), away from the timing
  notes' orange. The new row fields and the two settings come last, and the golden replay drops them
  (`without_new_fields`).
- A view hidden with `display:none` restarts its CSS animations when shown again, so an old "+5:34" delta would
  replay: `renderSet` clears it when there is no new one.
- **The window** gives the page the design's 400 × 820 on every system; the title bar comes on top (minimum page
  400 × 532). Tauri always sets `NSFullSizeContentViewWindowMask` on macOS (tauri#10225), which put the title bar
  inside the page; `main.rs` clears it. macOS 26 draws a 32 px title bar with the title on the left for binaries
  linked with its SDK. **User, 2026-12-07: don't use the `UIDesignRequiresCompatibility` opt-out; the chrome may
  differ from 1.x, the page must not.** Always on top uses macOS's status window level, set by hand (Tauri's is the
  floating level, below other apps' panels). Outside `--debug` there is no right-click menu, no zoom (pinch,
  ctrl-wheel, ⌘+), no text selection or dragging, and on Windows no browser accelerator keys; the menu bar is
  Tauri's default (it has no Reload, so ⌘R reaches only the page).
- **Commands:** `cargo run` (your library), `cargo run -- --demo` (an invented one, `demo.rs`), `--debug` (the web
  inspector), `--check` (the release build's smoke test: SQLCipher is linked and the page is embedded),
  `cargo run -- --preview [port]` (the page in a normal browser on the demo library, for screenshots; `?force=<state>`
  shows a state the demo can't reach by itself, `FORCE` in `app.js`: stale, updated, lineReset, gone, dbChanged,
  noLibrary, …). The preview can't show the native file dialog, the clipboard or real keyboard shortcuts: check
  those in the window.
- **Saved state** (`store.rs`): one `state.json` in the OS settings folder (macOS `~/Library/Application Support/
  Set-o-meter/`, Windows `%APPDATA%`, Linux `$XDG_CONFIG_HOME`), the same file 1.x wrote, so settings and lines survive
  the update. Written atomically, as a JSON tree in its own key order (`preserve_order`, one-space indent, `\r\n` on
  Windows as 1.x wrote it), so a 1.x file comes back byte for byte and keys this version doesn't know survive. A
  broken file starts over. Per library (keyed `id:path`): the last playlist, whether it was ever read (the startup
  sequence plays only then), and each playlist's moved line (`line.rs`). `setupDone` is set by Setup's last step;
  until then every launch opens Setup. `--demo`, the preview and the tests pass no path and never write the real
  file.
- **Settings** (`settings.rs`): one typed record; each setting's rule lives once in `Settings::set`. Loading the file
  is lenient (a bad value keeps its default); `save_settings` is strict: an unknown key or a bad value refuses the
  whole change (1.x saved anything the page sent; the page only sends valid values). Numbers stay
  `serde_json::Number`, so 90 stays 90 in the file and answers. Only `save_settings` writes the file's settings
  section.
- **The set-end line** (`line.rs`): saved as the track it follows (track key plus which occurrence, as a playlist can
  hold a track twice, plus its title for the notice when that track is removed), only when it differs from the
  ----- default. Row keys, placing a saved line and `compare` (the "new cues" note) are tested there without an
  `Api`. The per-library memory stays a JSON tree in the store, so a hand-edited file keeps what it holds.
- **Noticing changes** (`watch.rs`): `notify` watches the library files' folders (rekordbox: `master.db` and
  `master.db-wal`, which rekordbox writes first; XML: the file) and calls back once writes have been quiet for 0.5 s
  (`SETTLE`, cut from 2 s on 2026-12-05 so a window kept on top follows edits in about a second). One thread waits
  for quiet. macOS sends **no event** for writes into a file kept open, and that is how SQLite writes its `-wal`:
  rekordbox 7 wrote it on every edit with no event (2026-12-05), so the watcher also compares each file's size and
  modified time every 0.25 s (`PEEK`), on the computer's own drive only: on a network or USB drive each look is a
  round trip, and the polling watcher already looks there every 30 s. The callback reaches `Api` through a `Weak`;
  dropping the `Api` stops its watcher.
  The callback only means "look again": `Api::check` rereads and compares the shown playlist's tracks with what is
  shown; a change elsewhere only refreshes the picker's list quietly. "New cues on tracks …" names rows whose cues
  changed (and rows added), a removed track by its name (several are counted), or "order changed" when nothing else
  was found (user, 2026-12-26); other edits (BPM, length, a moved -----) change the numbers without being named.
  A change with the window in front shows the stale bar (the user may be mid-drag); in the background it reloads by
  itself, as on focus, so a window kept on top over the DJ software follows its edits live (user, 2026-12-05). Every
  window focus calls `check`, and a change reloads by itself with the "Updated from …" note and the changed rows
  glowing (`read_playlist` returns `changed` and `added` rows against the previous read).
- Events that end within `SETTLE` + 1 s of our own read are ignored, so a read can't trigger itself in a loop; a real
  write in that window is caught on the next write or focus. With rekordbox closed, our read-only open leaves an
  empty `master.db-wal` and `master.db-shm` beside `master.db` (1.x opened read-write, so SQLite removed them); the
  watcher sees the `-wal` appear once, inside that window. With rekordbox running, the files keep size and mtime.
  **Untested:** the polling watcher for libraries on `/Volumes/`, network or USB drives (FSEvents/inotify don't see
  those; it polls every 30 s, guessed from the path).
- macOS replays a folder's recent events when watching starts, so a watcher can fire once right after it starts;
  `check` turns that into nothing.
- Settings ends with the version (`start` answers it, from `Cargo.toml`) and a link to the releases page (user,
  2026-12-26). The app itself never looks for updates: it stays offline.
- Setup lists all six programs. Each row carries its kind's `cueNames`, so Setup's cue step offers the chosen
  program's slots before any read. A kind not found where its program keeps it can still be picked, then pointed at
  its file with "Change…". A kind's `file_filter` names its extensions; Serato's `database V2` has none, so its
  filter is `*`. The "can't read" screen offers an XML export only for rekordbox; elsewhere "Choose file…".
- A read that breaks partway (one orphaned playlist entry is enough) rejects the call instead of answering `error`.
  `openLibrary` and `switchPlaylist` catch that and show `libraryFailed` / `playlistFailed`: before, the last
  playlist's length stayed under the new playlist's name (user, 2026-12-26).

## How a set is timed

- Each track resolves to four times A–D: fade in starts, fade in done, fade out starts, fade out done.
- Overlap per transition = min(D−C of a track, B−A of the next). The set length is the sum of (D−A − outgoing overlap).
- **Cue modes:** fade cues (four cues mapped to A–D), start and end cues (two cues plus one fade length in bars), or no
  cues (whole tracks plus one overlap length in bars).
- **Fallback:** a track without usable cues (none of the mapped ones, or out of order) plays whole with 30 s fades
  (a Setup setting), capped at half its length, and a timing note. Bar lengths need the track's BPM; without one the
  fallback fades stand in. A track with no length counts as 0:00 with a note. A missing D means the track end, with a note.
- **Timing notes** have a kind (`engine::Note`) and a wording (`Timed::why`). Code, Rust or JS, tests the kind, never
  the wording; the short fold-out labels are `Note::short`. A note in the fold-out is a button that scrolls the
  tracklist to its row (user, 2026-12-26).
- **Tempo:** original, fixed BPM, or shift %. Every time in a track scales by the same factor. A track without a BPM
  can't follow a fixed one: it plays at its own tempo, with a timing note (user, 2026-12-26).
- **The set end:** the first track whose title is only dashes (`-----`) ends the set. It is never a row and never
  counted. A second one is ignored with a timing note. The user can drag the line elsewhere; that is remembered per
  playlist.
- **Target estimate:** if the set already reaches the target, the track it crosses on; otherwise extrapolate from the
  average time each track adds after overlaps. Shown as "~39 tracks · ~29 more needed": the total, then the gap to
  the set as it stands (user, 2026-12-04, replacing the design's "drag the line down N tracks"). Beside it, "End
  after track N" moves the line to the track that crosses the target (`View.fill`, user 2026-12-26): the set's own
  crossing track, else one below the line, timed for real, so N can differ from the estimate's average. Hidden when
  the line is there already or the whole playlist is too short.
- **Jumps** (`engine::Jump`, user 2026-12-10): how each track follows the one above it. Tempo, from the library BPM
  (the tempo setting plays no part), relative: up to 2.5 % smooth, up to 6.5 % a stretch, more a clash (172 → 174,
  165 → 175, 135 → 175 are the user's examples, pinned in tests); half or double time counts as the same tempo. Key,
  on the Camelot wheel: the same number, a neighbour, or the other ring on the same number are smooth; two steps, or
  one step and the other ring, a stretch; else a clash. A side without a BPM or key has no jump.

The engine is `engine.rs`: pure functions over reader `Track`s, all times in seconds, every UI number comes from it.
Where the original CLI and the agreed design differ (fallback fades, no-length tracks, a `-----` first meaning an empty
set rather than the whole playlist), the design wins. With the CLI's own fallback rules swapped in, the engine gives
the CLI's totals exactly; keep it that way when changing the maths.
Formatting matches 1.x to the character (`tests/golden_engine.rs`): Python's `%g` is ported (Rust's `{}` prints
12.3456789 and 1234567 differently), sort keys use full case folding (`caseless`: ß → ss, ς → σ), and `py_strip`
also strips U+001C–U+001F as Python's `str.strip()` did.

## Readers

Each kind of library is a `Kind` (`readers/base.rs`) beside its reader: Setup's row, the files the watcher watches, how
to open it (failing with `OpenError::Missing` / `OpenError::Unreadable`), the file dialog filter, and its file's name
in the status log. `libraries.rs` only lists the kinds (`setup()`, plus the demo) and looks one up by id; `api.rs`
names no library. A new library is its reader, its Kind, and one line in `setup()`. `tests/libraries.rs` checks that
every kind with a reader names files to watch. `Api::with_kinds` is the tests' seam for an invented library.

A Kind's shared parts are in `base.rs`: `chosen` (an empty saved path is none), `with_wal` (a database and its
`-wal`), `SetupRow::found` / `SetupRow::missing` ("not on Linux" only with a hint), `checked` (list the playlists
once, so a wrong file fails at open), `sort_cues` (every reader's cue order: by time, then name; `Api::check` compares
reads with `PartialEq`). The Kind trait takes the saved path on every call, and `api.rs` resolves the library per
call; resolving it once into a "located library" was left out (user, 2026-12-08: the shared helpers are enough).

Each reader names cue slots in its program's own words ("Hot cue A"); the `cueMap` setting picks four of them. The
names are also `Kind::cue_names`, the first four the default map. The map is one app-wide setting, so
`State::fit_cue_map` resets it to the library's default whenever it names a slot the chosen library lacks (on a
switch, or a stale saved file): otherwise every track would silently fall back. Serato, Traktor and Engine DJ all
say "Hot cue 1–8", so a map survives a switch between them.
**Memory cues are not read in v1** (user, 2026-12-04, after trying them): they have no slot, so they could only be
named by position, and adding one before the mix-in shifts every number without any timing note. DJs use them as
bar markers more than as fade points.

**Keys** (`readers/key.rs`): every reader turns its program's key into a `Key` (a Camelot number and ring), named
in the chosen notation (musical names in ASCII, "F#m": the bundled mono font has no ♯ or ♭). `Key::parse` reads Camelot, Open Key and note names; anything else is no key, as a wrong key would colour a
jump wrongly. rekordbox: `djmdContent.KeyID` → `djmdKey.ScaleName` ("Am", "F#m"; every key of a real library parsed,
2026-12-10); XML: `TRACK Tonality`, the same text (not yet compared against a real export). Traktor: `MUSICAL_KEY VALUE` 0–11 the major keys C–B by
semitone, 12–23 the minor ones (checked against `INFO KEY` in traktor-nml-utils' fixtures; Mixxx's importer counts from
1 and is off by one), else `INFO KEY` (Open Key). Mixxx: `library.key_id`, keys.proto's ChromaticKey (1–12 major C–B,
13–24 minor, 0 none); the `key` text keeps any tag's notation. Engine DJ: `Track.key`, libdjinterop's `musical_key`
(0 C, 1 Am, 2 G, 3 Em … 23 Dm; NULL none). Serato 3: the database's `tkey` text. Serato 4/5: `asset.key` text, else
`asset.key_value` (0–11 Camelot 1A–12A, 12–23 1B–12B, -1 none; from two third-party readers, not from Serato).
**Untested on real libraries:** every program's keys but rekordbox's.

- **rekordbox 6/7** (`readers/rekordbox.rs`): rbox finds `master.db` (from rekordbox's own settings, newest installed
  major 7 or 6 names the software) and unlocks it with the key it carries, so no key download and no internet are
  needed: the app has no unlock screen (user, 2026-12-04). rbox's connection is one decrypted diesel connection,
  opened read-only (`?mode=ro`, `query_only`); our own SQL runs on it (the queries pyrekordbox ran for 1.x). rbox pins
  `libsqlite3-sys`, so `rusqlite` is pinned to the release on the same one: one SQLite in the binary, SQLCipher.
  `djmdCue.Kind`: 0 memory cue, 1/2/3 = A/B/C, 5 = D, 6–9 = E–H, 4 never seen (checked against the XML export of the
  same library). A loop has `OutMsec > 0` (-1 on a plain cue). `DjmdContent.BPM` is BPM × 100, `Length` whole
  seconds, `InMsec` milliseconds. Playlist order is `Songs` by `TrackNo`. `Attribute`: 0 playlist, 1 folder, 4 smart
  playlist. Only cues are filtered on `rb_local_deleted`, as 1.x did. **Smart playlists:** rbox's own filter does not
  match what 1.x selected, so `rekordbox_smart.rs` ports pyrekordbox's filter to SQL (727 invented conditions select
  the same rows); **untested on a real smart playlist** (no library had one).
- **rekordbox XML** (`readers/rekordbox_xml.rs`, `roxmltree`): `POSITION_MARK Num` 0–7 = A–H, -1 a memory cue;
  `Type="4"` a loop; `Start` in seconds. `NODE Type` 0 folder, 1 playlist; `KeyType` 0 keys tracks by `TrackID`, 1 by
  `Location`. Nodes have no id, so a playlist's id is its folder path and name joined by tabs (a repeated name in one
  folder gets " #2"): it survives a re-export with playlists added elsewhere, unlike a position. A track's id is its
  `Location` (TrackIDs may be renumbered between exports). rekordbox track ids are `djmdContent.ID`.
- The real rekordbox library and its XML export read **identical** in 1.x and 2.0 (every playlist, entry and cue;
  checked 2026-12-08 on a copy).
- **The other four** were written from their formats' sources and checked against sample files found online (kept
  out of the repo: they hold real track names). The tests build invented equivalents in code. The SQLite readers open
  the database read-only (`base::open_sqlite`, a `?mode=ro` URI). Default folders: `base::user_folder` asks Windows
  for the Known Folders Music / Documents, which may have moved into OneDrive.
- **Traktor** (`readers/traktor.rs`, checked on Traktor 2–4 collections): `collection.nml` in
  `Documents/Native Instruments/Traktor <version>/`, the newest by mtime. A track's key is `VOLUME + DIR + FILE`, as
  `PRIMARYKEY KEY` (TYPE `TRACK` or `STEM`) names it. `CUE_V2 START` / `LEN` are milliseconds; `HOTCUE` 0–7 the slot,
  -1 none; `TYPE` 1 Fade In, 2 Fade Out, 4 grid marker, 5 loop. A cue can be a hot cue and a fade marker at once, so
  it comes back under both names. Older Traktor puts its AutoGrid marker on hot cue 1: a real cue there wins the slot.
  Smart playlists aren't listed (they hold a search). No playlist dates: Recently changed falls back to Name.
- **Mixxx** (`readers/mixxx.rs`, checked on a real Mixxx 2.5 database): `mixxxdb.sqlite` in `~/Library/Application
  Support/Mixxx` (or the sandboxed `~/Library/Containers/org.mixxx.mixxx/…`), `%LOCALAPPDATA%\Mixxx`, `~/.mixxx`.
  `cues.position` / `length` count stereo samples (÷ 2 ÷ `library.samplerate`). Intro (type 6) and outro (7) are
  ranges: `position` the start (-1 when unset), start + `length` the end (`length` 0 when unset); they are Mixxx's
  own fade markers, so "Intro start … Outro end" are the default A–D. A saved loop (type 4) on a hot cue button
  answers to that slot as a loop, like rekordbox's. Only `Playlists.hidden = 0` are listed (1 is
  Auto DJ, 2 the history); crates aren't, having no order. Mixxx drops deleted tracks from playlists itself.
  Mixxx's own analysis sets only intro start and outro end, so tracks without hand-set markers get timing notes; the
  intro/outro default stays anyway (user, 2026-12-04): those DJs can switch to start and end cues.
- **Engine DJ** (`readers/engine_dj.rs`): `Music/Engine Library/Database2/m.db`, or one on a drive. Schema major 2
  (Engine DJ 2.0–4.0) keeps `trackData` / `quickCues` on `Track`; major 3 (4.3 on) in `PerformanceData`; any other
  major is `OpenError::Unreadable`. Blobs are Qt's qCompress (4-byte big-endian length + zlib). Playlists and their
  entries are linked lists (`nextListId`, `nextEntityId`, 0 = last); every list is a playlist, parents included.
  Entries from another database (`databaseUuid` ≠ `Information.uuid`) are skipped: their track ids mean other tracks.
  **Untested on a library Engine DJ filled:** the one real `m.db` found was empty; rows were checked on databases
  built from libdjinterop's schema dumps for 2.0 and 5.0, with blobs encoded as libdjinterop encodes them. That is
  enough for a release (user, 2026-12-04).
- **Serato** (`readers/serato.rs`, `serato_tags.rs`): the library is the `_Serato_` folder in Music (the user points
  to it by choosing its `database V2`). Crates are `Subcrates/*.crate`, a subcrate's name joined by `%%`. Paths in
  crates and the database start at the root of the drive whose `_Serato_` lists them. Track details come from
  `database V2`; hot cues from the audio files' "Serato Markers2" tags (MP3 / WAV / AIFF ID3, M4A freeform atom, FLAC
  comment), checked against Mixxx's test dumps and two MP3s Serato tagged. The tags are parsed by our own code
  (it works and has tests). Parsed tags and lengths are cached by path, mtime and size (emptied at 4096 files). The
  sidebar order is `neworder.pref` (UTF-16 big-endian lines `[crate]Gigs%%Friday`); crates it doesn't list follow by
  name. Like Serato, the reader also lists the crates of every connected drive with a `_Serato_` folder
  (`drive_seratos`; on Windows it tries the letters A–Z), under the drive's name and with ids `"<drive>\t<crate>"`;
  the library's own crates keep bare ids (user, 2026-12-04, both). Not read: Ogg files, smart crates. `tlen` is
  missing from most `database V2` records (77 % of a real one), so a track without one is timed from its audio file's
  headers (`readers/audio_length.rs`: WAV, AIFF, FLAC, MP4, MP3; a truncated file reads as 1.x read it).
- **Serato 4 and 5** (`readers/serato_db.rs`) keep the library in `master.sqlite` (macOS `~/Library/Application
  Support/Serato/Library/`, Windows `%LOCALAPPDATA%\Serato\Library\`) and ignore the `.crate` files, so `SeratoKind`
  reads it whenever it exists (or is the chosen file), else the `_Serato_` folder. Crates are `container` rows under
  the "Serato Library" space's root (type 1; 2 is a smart crate), tracks `container_asset` by `list_order`, details
  `asset` (`length_ms`, `bpm` as a real). Ids match Serato 3's (crate path joined by `%%`, track path), so saved
  lines survive the upgrade. `portable_id` has no drive: the computer's drive starts at `/` (or `C:\`), a connected
  drive at the folder above the `_Serato_` in its `connection.database_uri`. A top-level container's `parent_id` is
  NULL or 0. The schema's triggers and indexes use Serato's own SQL functions and collation; reading needs neither.
  Checked on a database built from a real Serato 5.1 schema dump; **untested on a library Serato filled**. Unlike
  Serato 3, a crate can hold tracks from several drives, so drives get no crates of their own here.
- **Playlist order** (Settings, user 2026-12-04): Recently changed (the default), Name or "As in rekordbox". Readers fill
  `Playlist.order` (sidebar position: rekordbox walks folders by `Seq`, XML keeps document order) and
  `Playlist.changed`. rekordbox's date is the newest `updated_at` of the playlist row and its song rows (adding or
  moving tracks stamps the song rows, not always the playlist); a removal alone may not count. XML and Traktor have no
  dates, so Recently changed falls back to Name there. Mixxx: the newer of `date_modified` and the last track's
  `pl_datetime_added`; Engine DJ: `lastEditTime`; Serato: the crate file's mtime. Dates are read to the float as 1.x
  read them (`iso_utc`, `iso_datetime`). The page sorts (`sortedPlaylists` in `app.js`); newest-first mixes
  folders, so the picker drops its folder headings and prefixes each row with its folder.
- `tests/real_library.rs` is an opt-in smoke test over the local rekordbox library
  (`SET_O_METER_REAL_LIBRARY=1 cargo test --test real_library -- --nocapture`); it prints counts only.

## Decisions

- **What persists:** app-wide the library, cue mode and mapping, tempo, target length, Numbered, the startup-sequence
  switch, Always on top (set live from `save_settings`), the key and BPM columns and the key notation; per playlist the set-end line (it remembers the track it
  follows, not a position).
- **Auto-reload:** watch the library files; reload on a write while the window is in the background, and on focus.
- **Startup sequence:** a fixed 1.2 s, only the first time a library is read; any key skips it. A real read takes about
  0.3 s, so the plain progress screen shows only when a read really is slow.
- **Big number:** changes instantly, with "+5:34" / "−10:46" fading beside it. No rolling digits.
- **Scrollbar:** drawn by the app with `::-webkit-scrollbar`, with marks in the gutter for the set end and timing notes.
- **Reduce motion:** with the system setting on, every animation is instant.
- **Shortcuts:** ⌘ on macOS, Ctrl elsewhere.
- **Drives dropdown (user 2026-12-10):** rekordbox keeps tracks it once read open on a USB stick (on a deck or not),
  so neither it nor the file manager ejects the stick while rekordbox runs. The strip's "Drives" (left of Settings, a
  design change the user asked for; it replaced a macOS menu-bar menu) lists the drives (`drives`, read on each
  open) and calls `eject_drive`, which ejects only a path `eject::drives()` lists and goes through `Shell::eject` to
  `drives` in `main.rs`, so the preview and the tests never eject. The dialogs are native (Tauri's dialog plugin).
  Flow (`eject.rs`): a plain eject; if refused, it finds the holders (`lsof` on the mount point) and offers a forced
  eject, refused if a file open for writing changed in the last 10 s (`IDLE`) or lsof sees no holder (another user's
  process, lsof missing). "Open for writing" alone is not enough: rekordbox keeps the stick's own library
  (`exportLibrary.db`, `exportSyncCore.db`, SQLite in WAL mode) open read-write as long as the stick is in, and
  writes it only when plugged in or exporting. A forced unmount still writes out what was written; only readers lose
  their files. Per system: macOS `diskutil eject`, forced `diskutil unmount force` + eject (rekordbox 7 survived it,
  checked 2026-12-10). Linux: drives under `/media`, `/run/media`; `udisksctl unmount` + `power-off`, forced
  `sync -f` + `udisksctl unmount --force` (lazy). Windows: removable drives (`Win32_LogicalDisk` type 2 via
  PowerShell); Explorer's Eject verb, success being the letter gone within 5 s; no lsof, so the holders go unnamed
  and "being written" is any file on the drive changed within `IDLE` (`changed_lately`); forced is FlushFileBuffers +
  FSCTL_DISMOUNT_VOLUME in PowerShell's C#, then the Eject verb (may need administrator rights: error 5 says so).
  **Windows and Linux are untested by hand.** rekordbox can't be told to unload a deck: it has no scripting
  dictionary.
- **Windows and Linux** are written for but never run by hand; `.github/workflows/test.yml` runs the checks on all
  three. Copying goes through Tauri's clipboard plugin on every system. rekordbox has no Linux version; Traktor,
  Serato and Engine DJ neither, but a file from a drive can be chosen. On Linux the window draws with the system's
  WebKitGTK 4.1: the page, both fonts, the custom scrollbar and its gutter marks render as on macOS (checked under
  xvfb); **Always on top is untested on Linux** (no window manager there).
- **Scope:** keep the code small and plain. The UI follows the agreed design; design changes need the user's OK.

## Releases

Only when the user asks for one. Tauri builds (`cargo tauri build`, `tauri.conf.json`, `packaging/`), the
tag-triggered `.github/workflows/build.yml`, the version bump, signing, the DMG, the AppImage and the bundled
licences: the project skill `release` (`.claude/skills/release/`). macOS ships for Apple Silicon only (user,
2026-12-04). The hidden `--check` flag (`self_check` in `main.rs`) is the build's smoke test.

## Public repo: no real data

No real track, artist, playlist or library data in code, tests, fixtures or commits: invent it. Never commit a
database, an XML export or a database key (`.gitignore` blocks the usual files). Real libraries are for manual QA only,
and their output stays out of the repo.

## Commits

Several Claude sessions may work in this checkout at once. A commit takes only your own work, and nothing you do
touches theirs.

- **A finished task is committed locally, without asking.** Finished means checked: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test` pass. A task that fails its checks or is half done is
  not committed; say what is left instead.
- **Never push, tag or release.** The user decides what goes to GitHub, and when. End your report with what you
  committed (hash and title) and that it is not pushed.
- **Before committing, find out who else is at work:**
  1. `ListAgents`: which other sessions run in this repo, and whether they are busy or idle.
  2. `.claude/hooks/owners.sh --mine <your session id>` (the id is in the note your first edit got from the
     `record-edit` hook; every Edit / Write is recorded per session in `.git/claude-sessions/`). It marks each
     uncommitted file `mine`, `SHARED` (you and another session edited it), `OTHER` (only another session) or `unknown`
     (no session recorded it: hand edits, or files changed by shell commands).
- **Change source files with Edit / Write only, never with sed, python or heredocs:** only those tools are recorded,
  and a scripted edit leaves your own file `unknown`, which another session can't tell from a stray change. Files made
  by cargo (`Cargo.lock`), `cargo fmt`, or copied in with `cp` stay `unknown`.
- **What goes in:** `mine` files, staged by name (`git add <paths>`, never `-A` or `.`); `unknown` files only if your
  own commands made them; never `OTHER`. A `SHARED` file: stage only your hunks (`git diff <file> > own.patch`, keep
  yours, `git apply --cached own.patch`), after telling the other session via `SendMessage`.
- **The index is shared by every session.** Stage and commit in one command, after checking nothing else is staged:
  `git diff --cached --quiet && git add <paths> && git commit …`.
- **Never touch another session's work in progress:** no `git stash`, `git checkout -- <file>`, `git reset --hard`,
  `git clean`, no reverting a file you didn't change, no killing processes by name (stop only the PID you started), and
  no `cargo fmt` over the whole crate while other sessions are busy: format your own files by name
  (`rustfmt --edition 2021 <files>`).
- One commit per task. The title says what changed for the app in plain words, the body why, when it isn't obvious.
  Commit as `fraktvred <251666904+fraktvred@users.noreply.github.com>` (set locally in this repo). **No Claude in
  commits:** no `Co-Authored-By: Claude` line, no session link, no other mention of Claude or a session; name this file
  "the project notes" in a title. Look at `git diff --cached --stat` before committing: it should hold exactly your
  task.
- Never amend, rebase or reset a commit you did not just make, and never anything already pushed. Hooks are not skipped.
