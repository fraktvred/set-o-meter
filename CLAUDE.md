# CLAUDE.md

Set-o-meter: a free, open-source desktop app (macOS, Windows, Linux). It reads a DJ's library and shows how long a
playlist plays as a mixed set. This file is the project's decision record and is public, like the rest of the repo:
no personal details, no paths on any one machine, nothing about anyone's library.

The codebase is written and kept by agents. Write for the next agent, which arrives with an empty context: explicit
names, small functions, comments that say why. Record every non-obvious decision or gotcha here.

## Stack

- Python 3.12 and uv. `src/set_o_meter/` is the package.
- The UI is plain HTML, CSS and JS with no framework, in a pywebview window. Python exposes a small JS API: libraries,
  playlists, read playlist, settings, the set-end line, a change check, copy tracklist. watchdog watches the library. Inter and Geist Mono are bundled locally, never loaded from the web.
- Readers sit behind one interface (`readers/base.py`) and return tracks with length, BPM, every cue and playlist order.
  **Readers never write to a library.**

## The UI

- `app.py` holds the window and `Api`, the only thing the page calls (`window.pywebview.api.<method>`). Every number
  comes from `engine`; `ui/app.js` only formats and draws. Answers must be plain JSON (`tests/test_app.py` checks).
  pywebview runs calls on worker threads, possibly at once: library access goes through `Api._lock`. A call takes
  under 1 ms on macOS, so a drag asks Python for each new set end; only the newest answer is drawn (`S.seq`).
- Every read reopens the library: a long-lived pyrekordbox session keeps its snapshot, so a reload would show old cues.
- `view` returns a start time for every row, not only those in the set: a row's start doesn't depend on where the set
  ends, so rows a drag pulls in show their times before the answer arrives.
- `ui/app.js` updates the DOM in place. The set-end line is one absolutely placed element that never moves in the DOM
  (moving or rebuilding it during a drag loses pointer capture); the row after it gets a top margin instead.
  `ROW` / `LINE` / `PAD` there must match `.row` / `.line` / `.tracks` in `app.css`.
- A view hidden with `display:none` restarts its CSS animations when shown again, so an old "+5:34" delta would
  replay: `renderSet` clears it when there is no new one.
- The window is 400 × 848 because the height includes the title bar; the page gets the design's 820 on macOS.
- `uv run set-o-meter --demo` opens an invented library (`demo.py`). `uv run python -m set_o_meter.preview [port]`
  serves the page to a normal browser on the same demo library for screenshots; `?force=<state>` shows a state the
  demo can't reach by itself (`FORCE` in `app.js`: stale, updated, lineReset, gone, dbChanged, noLibrary, …). The
  preview can't show the native file dialog, the clipboard or real keyboard shortcuts: check those in the window.
- **Saved state** (`store.py`): one `state.json` in the OS settings folder (macOS `~/Library/Application Support/
  Set-o-meter/`, Windows `%APPDATA%`, Linux `$XDG_CONFIG_HOME`), written atomically; a broken file or a bad value
  falls back to the defaults. Per library (keyed `id:path`): the last playlist, whether it was ever read (the startup
  sequence plays only then), and each playlist's moved line as the track it follows: track id plus which occurrence
  (a playlist can hold a track twice), plus its title for the notice when that track is removed. The line is saved
  only when it differs from the ----- default. `setupDone` is set by Setup's last step; until then every launch opens
  Setup. `--demo`, the preview and the tests pass no path and never write the real file.
- **Noticing changes** (`watch.py`): watchdog watches the library files' folders (rekordbox: `master.db` and
  `master.db-wal`, which rekordbox writes first; XML: the file) and calls back once writes have been quiet for 0.5 s
  (`SETTLE`, cut from 2 s on 2026-12-05 so a window kept on top follows edits in about a second).
  macOS sends **no event** for writes into a file kept open, and that is how SQLite writes its `-wal`: rekordbox 7
  wrote it on every edit with no event (2026-12-05), so the watcher also compares each file's size and modified time
  every 0.25 s (`PEEK`), on the computer's own drive only: on a network or USB drive each look is a round trip, and
  the polling observer already looks there every 30 s. Our own reads leave both unchanged (checked with rekordbox open).
  The callback only means "look again": `Api.check` rereads and compares the shown playlist's tracks with what is
  shown; a change elsewhere only refreshes the picker's list quietly. "New cues on tracks …" names rows whose cues
  changed (and rows added); other edits change the numbers without being named.
  A change with the window in front shows the stale bar (the user may be mid-drag); in the background it reloads by
  itself, as on focus, so a window kept on top over the DJ software follows its edits live (user, 2026-12-05). Every
  window focus calls `check`, and a change reloads by itself with the "Updated from …"
  note and the changed rows glowing (`read_playlist` returns `changed` and `added` rows against the previous read).
- Our own reads cause no events on `master.db` when rekordbox is closed (checked on a real library). Events that end
  within `SETTLE` + 1 s of our own read are ignored anyway, so a read can't trigger itself in a loop; a real write in
  that window is caught on the next write or focus. **Untested:** events with rekordbox running, and the polling observer for libraries on
  `/Volumes/`, network or USB drives (FSEvents/inotify don't see those; it polls every 30 s, guessed from the path).
- macOS replays a folder's recent events when watching starts, so a watcher can fire once right after it starts;
  `check` turns that into nothing.
- Setup lists all six programs. Each row carries its kind's `cueNames`, so Setup's cue step offers the chosen
  program's slots before any read. A kind not found where its program keeps it can still be picked, then pointed at
  its file with "Change…". `file_filter` must parse with pywebview's `parse_file_type` ("Name (*.ext)") or the dialog
  raises (`test_libraries.py` checks); Serato's `database V2` has no extension, so its filter is `*.*`. The "can't read" screen offers an XML export only for rekordbox; elsewhere "Choose file…".

## How a set is timed

- Each track resolves to four times A–D: fade in starts, fade in done, fade out starts, fade out done.
- Overlap per transition = min(D−C of a track, B−A of the next). The set length is the sum of (D−A − outgoing overlap).
- **Cue modes:** fade cues (four cues mapped to A–D), start and end cues (two cues plus one fade length in bars), or no
  cues (whole tracks plus one overlap length in bars).
- **Fallback:** a track without usable cues (none of the mapped ones, or out of order) plays whole with 30 s fades
  (a Setup setting), capped at half its length, and a timing note. Bar lengths need the track's BPM; without one the
  fallback fades stand in. A track with no length counts as 0:00 with a note. A missing D means the track end, with a note.
- **Timing notes** have a kind (`engine.Note`) and a wording (`Timed.why`). Code, Python or JS, tests the kind, never
  the wording; the short fold-out labels are `engine.SHORT_NOTE`, keyed by kind.
- **Tempo:** original, fixed BPM, or shift %. Every time in a track scales by the same factor.
- **The set end:** the first track whose title is only dashes (`-----`) ends the set. It is never a row and never
  counted. A second one is ignored with a timing note. The user can drag the line elsewhere; that is remembered per
  playlist.
- **Target estimate:** if the set already reaches the target, the track it crosses on; otherwise extrapolate from the
  average time each track adds after overlaps. Shown as "~39 tracks · ~29 more needed": the total, then the gap to
  the set as it stands (user, 2026-12-04, replacing the design's "drag the line down N tracks").

The engine is `engine.py`: pure functions over reader `Track`s, all times in seconds, every UI number comes from it.
Where the original CLI and the agreed design differ (fallback fades, no-length tracks, a `-----` first meaning an empty
set rather than the whole playlist), the design wins. With the CLI's own fallback rules swapped in, the engine gives
the CLI's totals exactly; keep it that way when changing the maths.

## Readers

Each kind of library is a `Kind` (`readers/base.py`) beside its reader: Setup's row, the files the watcher watches, how
to open it (raising `LibraryMissing` / `LibraryUnreadable`), the file dialog filter, and its file's name in the status
log. `libraries.py` only lists the kinds (`SETUP`, plus the demo) and looks one up by id; `app.py` names no library.
A new library is its reader, its Kind, and one line in `SETUP`. `tests/test_libraries.py` checks that every kind with a
reader names files to watch.

Each reader names cue slots in its program's own words ("Hot cue A"); `Settings.cue_map` picks four of them. The
names are also `Kind.cue_names`, the first four the default map. The map is one app-wide setting, so `Api._fit_cue_map`
resets it to the library's default whenever it names a slot the chosen library lacks (on a switch, or a stale saved
file): otherwise every track would silently fall back. Serato, Traktor and Engine DJ all say "Hot cue 1–8", so a map
survives a switch between them.
**Memory cues are not read in v1** (user, 2026-12-04, after trying them): they have no slot, so they could only be
named by position, and adding one before the mix-in shifts every number without any timing note. DJs use them as
bar markers more than as fade points.

- **rekordbox 6/7** (`readers/rekordbox.py`): pyrekordbox `>=0.5,<0.6`. 0.5 renamed `db6` to `masterdb` and
  `Rekordbox6Database` to `MasterDatabase` (the old name goes in 0.6). It finds `master.db` and unlocks it with a key
  it ships, so no key download and no internet are needed: the app has no unlock screen (user, 2026-12-04).
  `djmdCue.Kind`: 0 memory cue, 1/2/3 = A/B/C, 5 = D,
  6–9 = E–H, 4 never seen (checked against the XML export of the same library). A loop has `OutMsec > 0` (-1 on a
  plain cue). `DjmdContent.BPM` is BPM × 100, `Length` whole seconds, `InMsec` milliseconds. Playlist order is
  `Songs` by `TrackNo`. `Attribute`: 0 playlist, 1 folder, 4 smart playlist; smart playlists go through
  `get_playlist_contents` and are **untested** (no sample library had one).
- **rekordbox XML** (`readers/rekordbox_xml.py`): standard library only. `POSITION_MARK Num` 0–7 = A–H, -1 a memory
  cue; `Type="4"` a loop; `Start` in seconds. `NODE Type` 0 folder, 1 playlist; `KeyType` 0 keys tracks by
  `TrackID`, 1 by `Location`. Nodes have no id, so a playlist's id is its folder path and name joined by tabs (a
  repeated name in one folder gets " #2"): it survives a re-export with playlists added elsewhere, unlike a position.
  A track's id is its `Location` (TrackIDs may be renumbered between exports). rekordbox track ids are `djmdContent.ID`.
  Readers return cues sorted by time.
- **The other four** were written from their formats' sources and checked against sample files found online (kept
  out of the repo: they hold real track names). The tests build invented equivalents in code. The SQLite readers open
  the database read-only (`base.open_sqlite`, a `?mode=ro` URI). Default folders: `base.user_folder` asks Windows'
  registry for Music / Documents, which may have moved into OneDrive.
- **Traktor** (`readers/traktor.py`, checked on Traktor 2–4 collections): `collection.nml` in
  `Documents/Native Instruments/Traktor <version>/`, the newest by mtime. A track's key is `VOLUME + DIR + FILE`, as
  `PRIMARYKEY KEY` (TYPE `TRACK` or `STEM`) names it. `CUE_V2 START` / `LEN` are milliseconds; `HOTCUE` 0–7 the slot,
  -1 none; `TYPE` 1 Fade In, 2 Fade Out, 4 grid marker, 5 loop. A cue can be a hot cue and a fade marker at once, so
  it comes back under both names. Older Traktor puts its AutoGrid marker on hot cue 1: a real cue there wins the slot.
  Smart playlists aren't listed (they hold a search). No playlist dates: Recently changed falls back to Name.
- **Mixxx** (`readers/mixxx.py`, checked on a real Mixxx 2.5 database): `mixxxdb.sqlite` in `~/Library/Application
  Support/Mixxx` (or the sandboxed `~/Library/Containers/org.mixxx.mixxx/…`), `%LOCALAPPDATA%\Mixxx`, `~/.mixxx`.
  `cues.position` / `length` count stereo samples (÷ 2 ÷ `library.samplerate`). Intro (type 6) and outro (7) are
  ranges: `position` the start (-1 when unset), start + `length` the end (`length` 0 when unset); they are Mixxx's
  own fade markers, so "Intro start … Outro end" are the default A–D. A saved loop (type 4) on a hot cue button
  answers to that slot as a loop, like rekordbox's. Only `Playlists.hidden = 0` are listed (1 is
  Auto DJ, 2 the history); crates aren't, having no order. Mixxx drops deleted tracks from playlists itself.
  Mixxx's own analysis sets only intro start and outro end, so tracks without hand-set markers get timing notes; the
  intro/outro default stays anyway (user, 2026-12-04): those DJs can switch to start and end cues.
- **Engine DJ** (`readers/engine_dj.py`): `Music/Engine Library/Database2/m.db`, or one on a drive. Schema major 2
  (Engine DJ 2.0–4.0) keeps `trackData` / `quickCues` on `Track`; major 3 (4.3 on) in `PerformanceData`; any other
  major is `LibraryUnreadable`. Blobs are Qt's qCompress (4-byte big-endian length + zlib). Playlists and their
  entries are linked lists (`nextListId`, `nextEntityId`, 0 = last); every list is a playlist, parents included.
  Entries from another database (`databaseUuid` ≠ `Information.uuid`) are skipped: their track ids mean other tracks.
  **Untested on a library Engine DJ filled:** the one real `m.db` found was empty; rows were checked on databases
  built from libdjinterop's schema dumps for 2.0 and 5.0, with blobs encoded as libdjinterop encodes them. That is
  enough for a release (user, 2026-12-04).
- **Serato** (`readers/serato.py`, `serato_tags.py`): the library is the `_Serato_` folder in Music (the user points
  to it by choosing its `database V2`). Crates are `Subcrates/*.crate`, a subcrate's name joined by `%%`. Paths in
  crates and the database start at the root of the drive whose `_Serato_` lists them. Track details come from
  `database V2`; hot cues from the audio files' "Serato Markers2" tags (MP3 / WAV / AIFF ID3, M4A freeform atom, FLAC
  comment), checked against Mixxx's test dumps and two MP3s Serato tagged. The tags are parsed by our own code
  (it works and has tests). Parsed tags are cached by file mtime and size. The sidebar order is
  `neworder.pref` (UTF-16 big-endian lines `[crate]Gigs%%Friday`); crates it doesn't list follow by name. Like
  Serato, the reader also lists the crates of every connected drive with a `_Serato_` folder (`drive_seratos`), under
  the drive's name and with ids `"<drive>\t<crate>"`; the library's own crates keep bare ids (user, 2026-12-04, both).
  Not read: Ogg files, smart crates. `tlen` is missing from most `database V2` records (77 % of a real one), so a
  track without one is timed from its audio file's headers (`readers/audio_length.py`: WAV, AIFF, FLAC, MP4, MP3).
- **Serato 4 and 5** (`readers/serato_db.py`) keep the library in `master.sqlite` (macOS `~/Library/Application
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
  `pl_datetime_added`; Engine DJ: `lastEditTime`; Serato: the crate file's mtime. The page sorts (`sortedPlaylists` in `app.js`); newest-first mixes
  folders, so the picker drops its folder headings and prefixes each row with its folder.
- `tests/test_real_library.py` is an opt-in smoke test over the local rekordbox library
  (`SET_O_METER_REAL_LIBRARY=1`); it prints counts only.

## Decisions

- **What persists:** app-wide the library, cue mode and mapping, tempo, target length, Numbered, the startup-sequence
  switch and Always on top (pywebview's `window.on_top`, set live from `save_settings`); per playlist the set-end line (it remembers the track it follows, not a position).
- **Auto-reload:** watch the library files; reload on a write while the window is in the background, and on focus.
- **Startup sequence:** a fixed 1.2 s, only the first time a library is read; any key skips it. A real read takes about
  0.3 s, so the plain progress screen shows only when a read really is slow.
- **Big number:** changes instantly, with "+5:34" / "−10:46" fading beside it. No rolling digits.
- **Scrollbar:** drawn by the app with `::-webkit-scrollbar`, with marks in the gutter for the set end and timing notes.
- **Reduce motion:** with the system setting on, every animation is instant.
- **Shortcuts:** ⌘ on macOS, Ctrl elsewhere.
- **Windows and Linux** are written for but never run by hand; `.github/workflows/test.yml` runs the checks on all
  three. Copying: Windows through the Win32 clipboard via ctypes (clip.exe would flash a console window and guess the
  encoding; the ctypes code is untested), Linux through wl-copy, xclip or xsel, whichever runs for the session's
  display. rekordbox has no Linux version; Traktor, Serato and Engine DJ neither, but a file from a drive can be
  chosen. On Linux pywebview runs on Qt (user, 2026-12-04): `pywebview[pyside6]`, Linux only, as PySide6 is LGPL
  where PyQt6 (the `qt` extra) is GPL. Qt's web view is Chromium, so the scrollbar CSS works as on Windows.
- **Scope:** keep the code small and plain. The UI follows the agreed design; design changes need the user's OK.

## Releases

Only when the user asks for one. PyInstaller builds (`packaging/`), the tag-triggered `.github/workflows/build.yml`, the
version bump, signing and the DMG: the project skill `release` (`.claude/skills/release/`). macOS ships for Apple
Silicon only (user, 2026-12-04). The frozen app's hidden `--check` flag (`app.self_check`) is the build's smoke test:
a module imported lazily belongs in it.

## Public repo: no real data

No real track, artist, playlist or library data in code, tests, fixtures or commits: invent it. Never commit a
database, an XML export or a database key (`.gitignore` blocks the usual files). Real libraries are for manual QA only,
and their output stays out of the repo.

## The Rust rewrite (branch `rust` only)

The app is being ported to Rust on the `rust` branch, following `docs/set-o-meter-rust-plan.md` in the workspace
above this repo (user, 2026-12-07). On that branch, and only there, these rules replace their counterparts below:

- Every rewrite commit goes to `rust`; `main` stays the releasable MIT 1.x until the cutover merges the branch.
- **Agents may push the `rust` branch**, so CI builds Windows and Linux. Never `main`, never a tag, never a
  release, never a force push.
- From the commit that adds rbox, the app on this branch is GPL-3.0-only (rbox is); `main` stays MIT.
- `test.yml` runs on every push, `rust` included.

Where the Rust code goes past a plain port (2026-12-08):

- **Settings are typed** (`settings.rs`): each setting's rule lives once in `Settings::set`. Loading the file is
  lenient (a bad value keeps its default); `save_settings` is strict: an unknown key or a bad value refuses the whole
  change, where 1.x saved anything the page sent. Numbers stay `serde_json::Number`, so 90 stays 90 in the file and
  answers. Only `save_settings` writes the file's settings section.
- **The set-end line** (`line.rs`): row keys, placing a saved line, what a moved line saves, and `compare` for the
  "new cues" note, each tested there without an `Api`. The per-library memory stays a JSON tree in the store, so a
  hand-edited or newer file keeps what this version doesn't know.
- **Answers** in `api.rs` are typed structs, turned into JSON by `answer()`; their field order is the golden order.
- **A Kind's shared parts are in `readers/base.rs`**: `chosen` (an empty saved path is none), `with_wal` (a database
  and its `-wal`), `SetupRow::found` / `SetupRow::missing` ("not on Linux" only with a hint), `checked` (list the
  playlists once so a wrong file fails at open). The Kind trait still takes the saved path on every call, and `api.rs`
  still resolves the library per call. Resolving it once into a "located library" was left out (user, 2026-12-08:
  the shared helpers are enough); Serato's two storage forms and connected drives made that shape unclear.

## Commits

Several Claude sessions may work in this checkout at once. A commit takes only your own work, and nothing you do
touches theirs.

- **A finished task is committed locally, without asking.** Finished means checked: `uv run ruff format`,
  `uv run ruff check` and `uv run pytest` pass. A task that fails its checks or is half done is not committed; say what
  is left instead.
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
  by `uv` (the lock file) or copied in with `cp` stay `unknown`.
- **What goes in:** `mine` files, staged by name (`git add <paths>`, never `-A` or `.`); `unknown` files only if your
  own commands made them; never `OTHER`. A `SHARED` file: stage only your hunks (`git diff <file> > own.patch`, keep
  yours, `git apply --cached own.patch`), after telling the other session via `SendMessage`.
- **The index is shared by every session.** Stage and commit in one command, after checking nothing else is staged:
  `git diff --cached --quiet && git add <paths> && git commit …`.
- **Never touch another session's work in progress:** no `git stash`, `git checkout -- <file>`, `git reset --hard`,
  `git clean`, no reverting a file you didn't change, no killing processes by name (stop only the PID you started), and
  no `ruff format` over the whole repo while other sessions are busy: format your own files by name.
- One commit per task. The title says what changed for the app in plain words, the body why, when it isn't obvious.
  Commit as `fraktvred <251666904+fraktvred@users.noreply.github.com>` (set locally in this repo). **No Claude in
  commits:** no `Co-Authored-By: Claude` line, no session link, no other mention of Claude or a session; name this file
  "the project notes" in a title. Look at `git diff --cached --stat` before committing: it should hold exactly your
  task.
- Never amend, rebase or reset a commit you did not just make, and never anything already pushed. Hooks are not skipped.
