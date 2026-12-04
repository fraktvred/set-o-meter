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
  `master.db-wal`, which rekordbox writes first; XML: the file) and calls back once writes have been quiet for 2 s.
  The callback only means "look again": `Api.check` rereads and compares the shown playlist's tracks with what is
  shown; a change elsewhere only refreshes the picker's list quietly. "New cues on tracks …" names rows whose cues
  changed (and rows added); other edits change the numbers without being named.
  A change with the window in front shows the stale bar (the user may be mid-drag); in the background nothing
  happens until focus. Every window focus calls `check`, and a change reloads by itself with the "Updated from …"
  note and the changed rows glowing (`read_playlist` returns `changed` and `added` rows against the previous read).
- Our own reads cause no events on `master.db` when rekordbox is closed (checked on a real library). Events that end
  within 3 s of our own read are ignored anyway, so a read can't trigger itself in a loop; a real write in that window
  is caught on the next focus. **Untested:** events with rekordbox running, and the polling observer for libraries on
  `/Volumes/`, network or USB drives (FSEvents/inotify don't see those; it polls every 30 s, guessed from the path).
- macOS replays a folder's recent events when watching starts, so a watcher can fire once right after it starts;
  `check` turns that into nothing.
- Setup lists all six programs; the four without a reader yet can't be picked (they come with step 5).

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

Each reader names cue slots in its program's own words ("Hot cue A"); `Settings.cue_map` picks four of them.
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
- **Playlist order** (Settings, user 2026-12-04): Recently changed (the default), Name or "As in rekordbox". Readers fill
  `Playlist.order` (sidebar position: rekordbox walks folders by `Seq`, XML keeps document order) and
  `Playlist.changed`. rekordbox's date is the newest `updated_at` of the playlist row and its song rows (adding or
  moving tracks stamps the song rows, not always the playlist); a removal alone may not count. XML has no dates, so
  Recently changed falls back to Name there. The page sorts (`sortedPlaylists` in `app.js`); newest-first mixes
  folders, so the picker drops its folder headings and prefixes each row with its folder.
- `tests/test_real_library.py` is an opt-in smoke test over the local rekordbox library
  (`SET_O_METER_REAL_LIBRARY=1`); it prints counts only.

## Decisions

- **What persists:** app-wide the library, cue mode and mapping, tempo, target length, Numbered and the startup-sequence
  switch; per playlist the set-end line (it remembers the track it follows, not a position).
- **Auto-reload:** watch the library files and reload when the window gets focus.
- **Startup sequence:** a fixed 1.2 s, only the first time a library is read; any key skips it. A real read takes about
  0.3 s, so the plain progress screen shows only when a read really is slow.
- **Big number:** changes instantly, with "+5:34" / "−10:46" fading beside it. No rolling digits.
- **Scrollbar:** drawn by the app with `::-webkit-scrollbar`, with marks in the gutter for the set end and timing notes.
- **Reduce motion:** with the system setting on, every animation is instant.
- **Shortcuts:** ⌘ on macOS, Ctrl elsewhere.
- **Scope:** keep the code small and plain. The UI follows the agreed design; design changes need the user's OK.

## Public repo: no real data

No real track, artist, playlist or library data in code, tests, fixtures or commits: invent it. Never commit a
database, an XML export or a database key (`.gitignore` blocks the usual files). Real libraries are for manual QA only,
and their output stays out of the repo.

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
