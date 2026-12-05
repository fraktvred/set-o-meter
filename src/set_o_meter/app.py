"""The window and the API its page calls (`window.pywebview.api.<method>` in ui/app.js).

Every number the page shows comes from `engine`; the page only formats and draws. pywebview runs API calls on worker
threads, possibly at the same time, so all library access goes through one lock. Attributes that start with `_` are
not exposed to the page.

What persists (store.py): the settings, and per library the last playlist and each playlist's moved set-end line. The
line is saved as the track it follows (its id, and which occurrence of it), not as a position, so it follows the
track when the playlist is reordered.
"""

import argparse
import os
import shutil
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path

from . import engine, libraries
from .demo import DemoKind
from .readers.base import OS, LibraryMissing, LibraryUnreadable, Playlist, Track
from .store import Store, default_path
from .watch import SETTLE, Watcher

UI = Path(__file__).parent / "ui" / "index.html"
POCKET = (400, 848)  # the window height includes the title bar; the page itself gets the design's 820 (macOS)

DEFAULTS = {
    "library": None,  # {"id": ..., "path": ...}
    "mode": "fade",
    "cueMap": ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"],
    "fadeBars": 16,
    "overlapBars": 32,
    "fallbackFade": 30,
    "tempo": "original",
    "fixedBpm": 128,
    "shiftPercent": 3,
    "target": 60,
    "numbered": False,
    "startupSequence": True,
    "onTop": False,  # the window floats above other apps, e.g. above rekordbox while building the set
    "playlistSort": "recent",  # the picker's order: name, recent (track list last changed) or library (sidebar order)
    "setupDone": False,  # set when Setup's last step reads the library; until then every launch opens Setup
}
CHOICES = {
    "mode": ("fade", "startEnd", "none"),
    "tempo": ("original", "fixed", "shift"),
    "playlistSort": ("name", "recent", "library"),
}


def valid_setting(key: str, value) -> bool:
    """For the saved file, which a person may have edited: a bad value falls back to its default."""
    if key == "library":
        return value is None or (isinstance(value, dict) and isinstance(value.get("id"), str))
    if key in CHOICES:
        return value in CHOICES[key]
    if key == "cueMap":
        return isinstance(value, list) and len(value) == 4 and all(isinstance(v, str) for v in value)
    default = DEFAULTS[key]
    if isinstance(default, bool):
        return isinstance(value, bool)
    return isinstance(value, int | float) and not isinstance(value, bool)


def engine_settings(s: dict) -> engine.Settings:
    return engine.Settings(
        mode=s["mode"],
        cue_map=tuple(s["cueMap"]),
        fade_bars=float(s["fadeBars"]),
        overlap_bars=float(s["overlapBars"]),
        fallback_fade=float(s["fallbackFade"]),
        tempo=s["tempo"],
        fixed_bpm=float(s["fixedBpm"]),
        shift_percent=float(s["shiftPercent"]),
    )


LINUX_COPY = (  # the first one installed wins; Wayland's only where Wayland runs
    (["wl-copy"], "WAYLAND_DISPLAY"),
    (["xclip", "-selection", "clipboard"], "DISPLAY"),
    (["xsel", "--clipboard", "--input"], "DISPLAY"),
)


def linux_copy_command(env: dict, installed) -> list[str]:
    for cmd, display in LINUX_COPY:
        if env.get(display) and installed(cmd[0]):
            return cmd
    raise RuntimeError("Copying needs wl-copy (Wayland) or xclip or xsel (X11) installed")


def copy_to_clipboard(text: str) -> None:
    if OS == "win":
        _windows_clipboard(text)
        return
    cmd = ["pbcopy"] if OS == "mac" else linux_copy_command(dict(os.environ), shutil.which)
    subprocess.run(cmd, input=text.encode(), check=True)


def _windows_clipboard(text: str) -> None:
    """Through the Win32 clipboard: clip.exe would flash a console window and guesses the text's encoding.
    Untested: written from the Win32 documentation, never run on Windows."""
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.WinDLL("user32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    # Handles and pointers are 64-bit: without these declarations ctypes would cut them to 32-bit ints.
    kernel32.GlobalAlloc.argtypes, kernel32.GlobalAlloc.restype = [wintypes.UINT, ctypes.c_size_t], wintypes.HGLOBAL
    kernel32.GlobalLock.argtypes, kernel32.GlobalLock.restype = [wintypes.HGLOBAL], wintypes.LPVOID
    kernel32.GlobalUnlock.argtypes = [wintypes.HGLOBAL]
    kernel32.GlobalFree.argtypes = [wintypes.HGLOBAL]
    user32.OpenClipboard.argtypes = [wintypes.HWND]
    user32.SetClipboardData.argtypes, user32.SetClipboardData.restype = (
        [wintypes.UINT, wintypes.HANDLE],
        wintypes.HANDLE,
    )
    GMEM_MOVEABLE, CF_UNICODETEXT = 0x0002, 13

    data = text.encode("utf-16-le") + b"\x00\x00"
    if not user32.OpenClipboard(None):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        user32.EmptyClipboard()
        handle = kernel32.GlobalAlloc(GMEM_MOVEABLE, len(data))
        ctypes.memmove(kernel32.GlobalLock(handle), data, len(data))
        kernel32.GlobalUnlock(handle)
        if not user32.SetClipboardData(CF_UNICODETEXT, handle):
            kernel32.GlobalFree(handle)  # the clipboard owns the memory only once SetClipboardData succeeds
            raise ctypes.WinError(ctypes.get_last_error())
    finally:
        user32.CloseClipboard()


def _playlist(p) -> dict:
    return {"id": p.id, "path": list(p.path), "count": p.count, "order": p.order, "changed": p.changed}


def occurrences(tracks: list[Track]) -> list[tuple[str, int]]:
    """Each track as (id, which occurrence of that id): a playlist may hold the same track twice."""
    seen: dict[str, int] = {}
    keys = []
    for t in tracks:
        key = t.id or f"{t.artist}/{t.title}"
        seen[key] = seen.get(key, 0) + 1
        keys.append((key, seen[key]))
    return keys


def compare(before: list[Track], after: list[Track]) -> tuple[list[int], list[int]]:
    """Rows (indexes into `after`'s set rows) whose cues changed since `before`, and rows that are new. Other edits
    (length, BPM, title) still change the numbers but aren't named: the note says "new cues on tracks …"."""
    old = engine.split_entries(before).tracks
    new = engine.split_entries(after).tracks
    by_key = dict(zip(occurrences(old), old, strict=True))
    changed, added = [], []
    for i, (key, t) in enumerate(zip(occurrences(new), new, strict=True)):
        if key not in by_key:
            added.append(i)
        elif by_key[key].cues != t.cues:
            changed.append(i)
    return changed, added


@dataclass(frozen=True)
class Snapshot:
    """One read of the library (`Api._read`)."""

    software: str
    cue_names: tuple[str, ...]
    playlists: list[Playlist]
    tracks: list[Track] | None  # the asked-for playlist's tracks; None when none was asked for or it is gone


class Api:
    def __init__(self, demo: bool = False, store_path: Path | None = None):
        self._lock = threading.Lock()
        self._store = Store(store_path)
        saved = self._store.section("settings")
        self._settings = {k: saved[k] if k in saved and valid_setting(k, saved[k]) else v for k, v in DEFAULTS.items()}
        if demo:
            self._settings.update(library={"id": DemoKind.id, "path": None}, setupDone=True)
        self._fit_cue_map()
        self._window = None
        self._tracks: list[Track] = []  # the shown playlist as last read: `check` compares a new read against it
        self._playlist_id: str | None = None
        self._watcher: Watcher | None = None
        self._watched: str | None = None  # the library key the watcher is for
        self._read_done = 0.0  # when our own last read ended: the file events it caused are not a change
        self._copies = True  # the preview server turns this off: it must never write the system clipboard

    # --- setup and settings -------------------------------------------------------------------------------------------

    def start(self) -> dict:
        """What the page needs to draw its first screen."""
        return {"os": OS, "settings": self._settings, "libraries": self.libraries()}

    def libraries(self) -> list[dict]:
        return libraries.available(self._settings["library"])

    def save_settings(self, changes: dict) -> dict:
        unknown = set(changes) - set(DEFAULTS)
        if unknown:
            raise ValueError(f"unknown settings: {sorted(unknown)}")
        self._settings.update(changes)
        if "onTop" in changes and self._window:  # the preview has no window
            self._window.on_top = bool(changes["onTop"])
        self._fit_cue_map()
        self._store.data["settings"] = dict(self._settings)
        self._store.save()
        return self._settings

    def _fit_cue_map(self) -> None:
        """Each program names its cue slots its own way ("Hot cue A" in rekordbox, "Intro start" in Mixxx). A map
        naming slots the chosen library lacks would time every track as cueless, so it becomes the library's default."""
        names = self._kind().cue_names
        if names and not set(self._settings["cueMap"]) <= set(names):
            self._settings["cueMap"] = list(names[:4])

    def _library(self) -> dict:
        return self._settings["library"] or {}

    def _library_key(self) -> str:
        lib = self._library()
        return f"{lib.get('id', '')}:{lib.get('path') or ''}"

    def _memory(self) -> dict:
        """What is remembered for the current library: {"lastPlaylist": id, "lines": {playlist id: line}}."""
        libs = self._store.section("libraries")
        key = self._library_key()
        if not isinstance(libs.get(key), dict):
            libs[key] = {}
        mem = libs[key]
        if not isinstance(mem.get("lines"), dict):
            mem["lines"] = {}
        return mem

    def _kind(self):
        return libraries.kind(self._library().get("id", ""))

    def _read(self, playlist_id: str | None = None) -> Snapshot | dict:
        """Open the library afresh, read it, close it. Every read goes through here: a long-lived session would keep
        its old snapshot, and the close time tells `_library_written` which file events were our own. The caller holds
        the lock. A library that can't be opened comes back as the page's error answer; an error while reading is
        raised."""
        try:
            reader = self._kind().open(self._library().get("path"))
        except LibraryMissing:
            return {"error": "noLibrary"}
        except LibraryUnreadable as e:
            return {"error": "dbChanged", "detail": str(e)}
        try:
            playlists = reader.playlists()
            listed = playlist_id in {p.id for p in playlists}
            tracks = reader.tracks(playlist_id) if listed else None
        finally:
            reader.close()
            self._read_done = time.monotonic()
        return Snapshot(reader.software, tuple(reader.cue_names), playlists, tracks)

    def choose_file(self, lib_id: str) -> str | None:
        """The file dialog for a library's file. Returns the path, or None when cancelled."""
        import webview

        types = tuple(dict.fromkeys((libraries.kind(lib_id).file_filter, "All files (*.*)")))
        picked = self._window.create_file_dialog(webview.FileDialog.OPEN, file_types=types)
        return picked[0] if picked else None

    def reset_window_size(self) -> None:
        """Back to the design's pocket size (user, 2026-12-04: a button left of Settings)."""
        if self._window:  # the preview has no window
            self._window.resize(*POCKET)

    def open_releases(self) -> None:
        import webbrowser

        webbrowser.open("https://github.com/fraktvred/set-o-meter/releases")

    # --- reading ------------------------------------------------------------------------------------------------------

    def first_read(self) -> bool:
        """Whether the chosen library was never read: the startup sequence plays only then. Opens nothing, so the page
        can pick its loading screen at once (a first open can take longer than the plain screen's 500 ms delay)."""
        return self._library_key() not in self._store.section("libraries")

    def open_library(self) -> dict:
        """Open the chosen library and list its playlists. Errors come back as a screen name, never raised."""
        started = time.monotonic()
        with self._lock:
            snap = self._read()
            if isinstance(snap, dict):
                return snap
            last = self._memory().get("lastPlaylist")
            self._store.save()
        self._watch()
        return {
            "software": snap.software,
            "cueNames": list(snap.cue_names),
            "playlists": [_playlist(p) for p in snap.playlists],
            "lastPlaylist": last,
            "seconds": time.monotonic() - started,
        }

    def read_playlist(self, playlist_id: str) -> dict:
        """Read one playlist afresh (the library may have changed since) and return its view at its saved set end.

        Also: the playlist list (it may have changed too), the rows that changed since this playlist's last read, and
        `lineReset`, the name of the track a saved line followed when that track is gone from the playlist."""
        lib = self._library()
        with self._lock:
            snap = self._read(playlist_id)
            if isinstance(snap, dict):
                return snap
            if snap.tracks is None:
                return {"error": "gone"}
            tracks = snap.tracks
            changed, added = compare(self._tracks, tracks) if playlist_id == self._playlist_id else ([], [])
            self._tracks, self._playlist_id = tracks, playlist_id
            mem = self._memory()
            mem["lastPlaylist"] = playlist_id
            cut, reset = self._saved_line(mem["lines"], playlist_id)
            self._store.save()
            name = next(p.name for p in snap.playlists if p.id == playlist_id)
        source = self._kind().source(lib.get("path"))
        view = self.view(cut)
        view.update(playlists=[_playlist(p) for p in snap.playlists], changed=changed, added=added, lineReset=reset)
        view["log"] = [
            ["library", snap.software],
            [source, "open"],
            ["playlist", name],
            ["tracks", str(view["count"])],
            ["timing notes", str(len(view["notes"]))],
            ["set ends", f"after {view['defaultCut']}" if view["hasMarker"] else "at the end"],
            ["total", engine.fmt(view["total"])],
        ]
        return view

    # --- the set-end line ---------------------------------------------------------------------------------------------

    def _saved_line(self, lines: dict, playlist_id: str) -> tuple[int | None, str | None]:
        """The saved line as a set end, or (None, the name of its track) when that track has left the playlist."""
        saved = lines.get(playlist_id)
        if not isinstance(saved, dict):
            return None, None
        keys = occurrences(engine.split_entries(self._tracks).tracks)
        if (saved.get("id"), saved.get("nth")) in keys:
            return keys.index((saved["id"], saved["nth"])) + 1, None
        del lines[playlist_id]
        return None, str(saved.get("name", ""))

    def set_line(self, cut: int | None) -> None:
        """Remember where the user put the line in the current playlist; None or the ----- default forgets it."""
        with self._lock:
            entries = engine.split_entries(self._tracks)
            lines = self._memory()["lines"]
            if cut is None or cut == entries.default_cut or not 0 < cut <= len(entries.tracks):
                lines.pop(self._playlist_id, None)
            else:
                key, nth = occurrences(entries.tracks)[cut - 1]
                lines[self._playlist_id] = {"id": key, "nth": nth, "name": entries.tracks[cut - 1].title}
            self._store.save()

    # --- noticing changes ---------------------------------------------------------------------------------------------

    def check(self) -> dict:
        """Whether the shown playlist's tracks changed (or it was deleted), and the playlist list as it is now, which
        the page takes quietly: a change elsewhere in the library is not "this playlist changed". The page asks on every
        focus; the watcher asks after a write. A failed read counts as no change: the next reload shows the error."""
        with self._lock:
            if self._playlist_id is None:
                return {"changed": False, "playlists": None}
            try:
                snap = self._read(self._playlist_id)
            except Exception:
                snap = None
            if not isinstance(snap, Snapshot):
                return {"changed": False, "playlists": None}
            # tracks None: the playlist is gone, which is a change too
            return {"changed": snap.tracks != self._tracks, "playlists": [_playlist(p) for p in snap.playlists]}

    def _watch(self) -> None:
        key = self._library_key()
        if key == self._watched:
            return
        if self._watcher:
            self._watcher.stop()
        files = self._kind().files(self._library().get("path"))
        self._watcher = Watcher(files, self._library_written) if files else None
        self._watched = key

    def _library_written(self) -> None:
        # Opening master.db makes SQLite create and remove its -wal file: events that end with our own read are ours.
        # shortcut: a real write in the same 3 s is missed too; the check on the next focus still catches it.
        if time.monotonic() - self._read_done < SETTLE + 1:
            return
        if self.check()["changed"] and self._window:
            self._window.evaluate_js("libraryChanged()")

    def view(self, cut: int | None) -> dict:
        """Everything the main screen draws for a set end; `cut` None means the ----- default."""
        with self._lock:
            tracks = self._tracks
        s = self._settings
        entries, timed, timing = engine.time_playlist(tracks, engine_settings(s), cut)
        est = engine.estimate(timing, float(s["target"]))
        in_set = len(timing.rows)
        # A row's start doesn't depend on where the set ends, so every row gets one: the page can show the times of
        # rows a drag brings into the set before this call answers. `end` (after the outgoing overlap) is in-set only.
        everything = engine.time_set(timed)
        rows = []
        for i, t in enumerate(timed):
            rows.append(
                {
                    "name": engine.display_name(t.track),
                    "start": everything.rows[i].start,
                    "end": timing.rows[i].end if i < in_set else None,
                    "why": t.why,
                    "note": t.note,
                    "short": engine.SHORT_NOTE[t.note] if t.note else "",
                }
            )
        notes = [
            {"num": str(i + 1), **{k: r[k] for k in ("name", "why", "note", "short")}}
            for i, r in enumerate(rows[:in_set])
            if r["note"]
        ]
        notes += [
            {
                "num": "–",
                "name": f"Second ----- after track {n}",
                "why": engine.SECOND_END,
                "note": "secondEnd",
                "short": engine.SHORT_NOTE["secondEnd"],
            }
            for n in entries.ignored_markers
        ]
        return {
            "rows": rows,
            "count": len(entries.tracks),
            "cut": in_set,
            "defaultCut": entries.default_cut,
            "hasMarker": any(engine.is_set_end(t.title) for t in tracks),
            "total": timing.total,
            "upper": timing.upper_bound,
            "per": timing.per_track,
            "target": float(s["target"]),
            "need": est.need,
            "crossesAt": est.crosses_at,
            "more": est.more,
            "notes": notes,
        }

    def copy_tracklist(self, cut: int | None) -> int:
        """Copy the set's tracklist and return how many lines it has."""
        with self._lock:
            tracks = self._tracks
        _, _, timing = engine.time_playlist(tracks, engine_settings(self._settings), cut)
        text = engine.tracklist(timing, bool(self._settings["numbered"]))
        if self._copies:
            copy_to_clipboard(text)
        return len(timing.rows)


def self_check() -> None:
    """`--check`, the release build's smoke test: loads what the window and the readers only import when first used,
    so a module missing from the frozen app fails the build, not a user's first read. No window opens."""
    import importlib
    import sys

    import sqlcipher3  # noqa: F401  pyrekordbox's native SQLCipher
    from pyrekordbox import MasterDatabase  # noqa: F401

    importlib.import_module("webview.platforms." + {"darwin": "cocoa", "win32": "edgechromium"}.get(sys.platform, "qt"))
    if not UI.exists():
        raise SystemExit(f"missing {UI}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Shows how long a DJ playlist plays as a mixed set.")
    parser.add_argument("--demo", action="store_true", help="open an invented library instead of yours")
    parser.add_argument("--debug", action="store_true", help="allow the web inspector")
    parser.add_argument("--check", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.check:
        self_check()
        return

    import webview

    api = Api(demo=args.demo, store_path=None if args.demo else default_path())  # the demo never saves
    api._window = webview.create_window(
        "Set-o-meter",
        str(UI),
        js_api=api,
        width=POCKET[0],
        height=POCKET[1],
        min_size=(400, 560),
        on_top=api._settings["onTop"],
        background_color="#14181f",
    )
    webview.start(debug=args.debug)
