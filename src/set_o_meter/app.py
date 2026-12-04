"""The window and the API its page calls (`window.pywebview.api.<method>` in ui/app.js).

Every number the page shows comes from `engine`; the page only formats and draws. pywebview runs API calls on worker
threads, possibly at the same time, so all library access goes through one lock. Attributes that start with `_` are
not exposed to the page.
"""

import argparse
import subprocess
import threading
import time
from pathlib import Path

from . import engine, libraries
from .readers.base import Track

UI = Path(__file__).parent / "ui" / "index.html"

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
}

# Fold-out labels: one short line per track; the full reason is the row's hover text.
SHORT = [
    ("whole track", "no cues"),
    ("to the track end", "no end cue"),
    ("cues out of order", "cues out of order"),
    ("loop", "has a loop"),
    ("no length", "no length"),
    ("no BPM", "no BPM"),
    ("Second set end", "ignored"),
]


def short_note(why: str) -> str:
    return next((label for start, label in SHORT if why.startswith(start)), why)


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


def copy_to_clipboard(text: str) -> None:
    if libraries.OS == "mac":
        cmd = ["pbcopy"]
    elif libraries.OS == "win":
        cmd = ["clip"]
    else:  # shortcut: Wayland or X11 needs wl-copy or xclip installed; bundle a fallback if Linux users miss it
        cmd = (
            ["wl-copy"]
            if subprocess.run(["which", "wl-copy"], capture_output=True).returncode == 0
            else [
                "xclip",
                "-selection",
                "clipboard",
            ]
        )
    # clip.exe reads the console code page, UTF-16 keeps names like "Kältezone" intact
    data = text.encode("utf-16-le") if libraries.OS == "win" else text.encode()
    subprocess.run(cmd, input=data, check=True)


class Api:
    def __init__(self, demo: bool = False):
        self._lock = threading.Lock()
        self._settings = dict(DEFAULTS)
        if demo:
            self._settings["library"] = {"id": "demo", "path": None}
        self._window = None
        self._tracks: list[Track] = []
        self._playlist_id: str | None = None
        self._copies = True  # the preview server turns this off: it must never write the system clipboard

    # --- setup and settings -------------------------------------------------------------------------------------------

    def start(self) -> dict:
        """What the page needs to draw its first screen."""
        return {"os": libraries.OS, "settings": self._settings, "libraries": self.libraries()}

    def libraries(self) -> list[dict]:
        return libraries.available(self._settings["library"])

    def save_settings(self, changes: dict) -> dict:
        unknown = set(changes) - set(DEFAULTS)
        if unknown:
            raise ValueError(f"unknown settings: {sorted(unknown)}")
        self._settings.update(changes)
        return self._settings

    def choose_file(self, lib_id: str) -> str | None:
        """The file dialog for a library's file. Returns the path, or None when cancelled."""
        import webview

        kinds = {"rekordboxXml": "rekordbox XML (*.xml)", "rekordbox": "rekordbox database (*.db)"}
        picked = self._window.create_file_dialog(
            webview.FileDialog.OPEN, file_types=(kinds.get(lib_id, "All files (*.*)"), "All files (*.*)")
        )
        return picked[0] if picked else None

    def open_releases(self) -> None:
        import webbrowser

        webbrowser.open("https://github.com/fraktvred/set-o-meter/releases")

    # --- reading ------------------------------------------------------------------------------------------------------

    def open_library(self) -> dict:
        """Open the chosen library and list its playlists. Errors come back as a screen name, never raised."""
        lib = self._settings["library"] or {}
        started = time.monotonic()
        with self._lock:
            try:
                reader = libraries.open_reader(lib.get("id", ""), lib.get("path"))
            except libraries.LibraryMissing:
                return {"error": "noLibrary"}
            except libraries.LibraryUnreadable as e:
                return {"error": "dbChanged", "detail": str(e)}
            playlists = reader.playlists()
        return {
            "software": reader.software,
            "cueNames": list(reader.cue_names),
            "playlists": [{"id": p.id, "path": list(p.path), "count": p.count} for p in playlists],
            "seconds": time.monotonic() - started,
        }

    def read_playlist(self, playlist_id: str) -> dict:
        """Read one playlist afresh (the library may have changed since) and return its view at the default set end."""
        lib = self._settings["library"] or {}
        with self._lock:
            try:
                reader = libraries.open_reader(lib.get("id", ""), lib.get("path"))
                ids = {p.id for p in reader.playlists()}
                if playlist_id not in ids:
                    return {"error": "gone"}
                self._tracks = reader.tracks(playlist_id)
            except libraries.LibraryMissing:
                return {"error": "noLibrary"}
            except libraries.LibraryUnreadable as e:
                return {"error": "dbChanged", "detail": str(e)}
            self._playlist_id = playlist_id
            software = reader.software
            name = next(p.name for p in reader.playlists() if p.id == playlist_id)
        if lib.get("path"):
            source = Path(lib["path"]).name
        else:
            source = "master.db" if lib.get("id") == "rekordbox" else "library"
        view = self.view(None)
        view["log"] = [
            ["library", software],
            [source, "open"],
            ["playlist", name],
            ["tracks", str(view["count"])],
            ["timing notes", str(len(view["notes"]))],
            ["set ends", f"after {view['defaultCut']}" if view["hasMarker"] else "at the end"],
            ["total", engine.fmt(view["total"])],
        ]
        return view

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
                    "short": short_note(t.why),
                }
            )
        notes = [
            {"num": str(i + 1), **{k: r[k] for k in ("name", "why", "short")}}
            for i, r in enumerate(rows[:in_set])
            if r["why"]
        ]
        ignored = "Second set end marker, ignored: the first one wins"
        notes += [
            {"num": "–", "name": f"Second ----- after track {n}", "why": ignored, "short": "ignored"}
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


def main() -> None:
    parser = argparse.ArgumentParser(description="Shows how long a DJ playlist plays as a mixed set.")
    parser.add_argument("--demo", action="store_true", help="open an invented library instead of yours")
    parser.add_argument("--debug", action="store_true", help="allow the web inspector")
    args = parser.parse_args()

    import webview

    api = Api(demo=args.demo)
    api._window = webview.create_window(
        "Set-o-meter",
        str(UI),
        js_api=api,
        width=400,
        height=848,  # the window height includes the title bar; the page itself gets the design's 820 (macOS)
        min_size=(400, 560),
        background_color="#14181f",
    )
    webview.start(debug=args.debug)
