"""Mixxx 2.x: reads mixxxdb.sqlite, read-only, with the standard library's sqlite3.

Checked against a real Mixxx 2.5 database (schema version 39). Mixxx's own sources say how it stores things:
`res/schema.xml`, `src/library/dao/cuedao.cpp`, `src/track/cue.cpp`, `src/util/cmdlineargs.cpp`.
"""

import os
import sqlite3
from datetime import UTC, datetime
from pathlib import Path, PurePath

from .base import OS, Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short, open_sqlite

HOTCUE, LOOP, INTRO, OUTRO = 1, 4, 6, 7  # cues.type; 2 is the main cue, 8 the audible range
HOTCUES = 8  # Mixxx has 36 slots; the decks show 8
VISIBLE = 0  # Playlists.hidden; 1 is the Auto DJ queue, 2 a history (set log) entry
# Intro and outro are Mixxx's own fade markers, so they come first: they are the default A–D.
CUE_NAMES = ("Intro start", "Intro end", "Outro start", "Outro end", *(f"Hot cue {n}" for n in range(1, HOTCUES + 1)))


def _seconds(samples: float, samplerate: int) -> float:
    return samples / 2 / samplerate  # positions count stereo samples: two per frame


def _utc(text: str | None) -> float | None:
    """Mixxx writes dates as "2026-09-23 12:22:19" in UTC."""
    try:
        return datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp() if text else None
    except ValueError:
        return None


def _cues(row, samplerate: int) -> list[Cue]:
    """One row of `cues` under the names it answers to. An intro or outro is a range: `position` is its start (-1 when
    only the end is set) and the end is the start plus `length` (0 when only the start is set)."""
    start, length = row["position"], row["length"] or 0
    if row["type"] in (HOTCUE, LOOP) and 0 <= row["hotcue"] < HOTCUES and start >= 0:
        # A saved loop on a hot cue button answers to that slot, marked as a loop, as rekordbox's loops are.
        return [Cue(f"Hot cue {row['hotcue'] + 1}", _seconds(start, samplerate), row["type"] == LOOP)]
    if row["type"] in (INTRO, OUTRO):
        word = "Intro" if row["type"] == INTRO else "Outro"
        cues = [Cue(f"{word} start", _seconds(start, samplerate))] if start >= 0 else []
        if length:
            cues.append(Cue(f"{word} end", _seconds(max(start, 0) + length, samplerate)))
        return cues
    return []


class MixxxReader:
    def __init__(self, path: Path):
        self._db = open_sqlite(path)
        self.software = "Mixxx"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        self._db.close()

    def playlists(self) -> list[Playlist]:
        # Crates aren't listed: they have no track order, and a set needs one. Mixxx has no playlist folders.
        rows = self._db.execute(
            """SELECT p.id, p.name, p.position, p.date_modified, count(t.id) AS n, max(t.pl_datetime_added) AS added
               FROM Playlists p LEFT JOIN PlaylistTracks t ON t.playlist_id = p.id
               WHERE p.hidden = ? GROUP BY p.id""",
            (VISIBLE,),
        ).fetchall()
        by_position = sorted(rows, key=lambda r: (r["position"] or 0, r["id"]))
        found = [
            Playlist(
                str(r["id"]),
                (r["name"] or "",),
                r["n"],
                by_position.index(r),
                max(filter(None, (_utc(r["date_modified"]), _utc(r["added"]))), default=None),
            )
            for r in rows
        ]
        return sorted(found, key=lambda p: p.name.lower())

    def tracks(self, playlist_id: str) -> list[Track]:
        rows = self._db.execute(
            """SELECT l.id, l.title, l.artist, l.duration, l.bpm, l.samplerate
               FROM PlaylistTracks t JOIN library l ON l.id = t.track_id
               WHERE t.playlist_id = ? ORDER BY t.position""",
            (int(playlist_id),),
        ).fetchall()
        ids = list({r["id"] for r in rows})
        cue_rows = self._db.execute(
            f"SELECT * FROM cues WHERE track_id IN ({','.join('?' * len(ids))})", ids
        ).fetchall()
        rate = {r["id"]: r["samplerate"] for r in rows}
        cues: dict[int, list[Cue]] = {}
        for c in cue_rows:
            if rate.get(c["track_id"]):  # without a sample rate no position can be turned into seconds
                cues.setdefault(c["track_id"], []).extend(_cues(c, rate[c["track_id"]]))
        return [
            Track(
                title=r["title"] or "",
                artist=r["artist"] or "",
                length=float(r["duration"] or 0),
                bpm=float(r["bpm"] or 0),
                cues=tuple(sorted(cues.get(r["id"], ()), key=lambda c: (c.at, c.name))),
                id=str(r["id"]),
            )
            for r in rows
        ]


def candidates(os_name: str, home: PurePath, env: dict) -> list[PurePath]:
    """Where Mixxx keeps mixxxdb.sqlite (`cmdlineargs.cpp`): Qt's AppLocalDataLocation on macOS and Windows, ~/.mixxx on
    Linux. The macOS App Store build is sandboxed; the Flatpak one may keep its own home."""
    if os_name == "mac":
        support = PurePath("Library", "Application Support", "Mixxx")
        return [home / support, home / "Library/Containers/org.mixxx.mixxx/Data" / support]
    if os_name == "win":
        local = env.get("LOCALAPPDATA")
        return [type(home)(local) / "Mixxx" if local else home / "AppData" / "Local" / "Mixxx"]
    return [home / ".mixxx", home / ".var/app/org.mixxx.Mixxx/.mixxx"]


def find_db() -> Path | None:
    found = [Path(c) / "mixxxdb.sqlite" for c in candidates(OS, Path.home(), dict(os.environ))]
    found = [p for p in found if p.is_file()]
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


class MixxxKind(Kind):
    id, name, sub = "mixxx", "Mixxx", "Reads the Mixxx library and its hotcues"
    ready = True
    file_filter = "Mixxx library (*.sqlite)"
    cue_names = CUE_NAMES

    def _path(self, path: str | None) -> Path | None:
        return Path(path) if path else find_db()

    def setup_row(self, path: str | None) -> SetupRow:
        found = self._path(path)
        if found and found.is_file():
            return SetupRow("found", home_short(found), True)
        return SetupRow("not found", "Mixxx isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        db = self._path(path)
        return [db, db.with_name(db.name + "-wal")] if db else []

    def open(self, path: str | None) -> MixxxReader:
        db = self._path(path)
        if not db:
            raise LibraryMissing
        reader = MixxxReader(db)  # open_sqlite raises LibraryMissing / LibraryUnreadable
        try:
            reader.playlists()  # a database that isn't Mixxx's fails here, not on the first playlist
        except sqlite3.Error as e:
            reader.close()
            raise LibraryUnreadable(str(e)) from e
        return reader

    def source(self, path: str | None) -> str:
        return "mixxxdb.sqlite"
