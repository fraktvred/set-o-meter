"""Engine DJ 2 and newer (Denon / Numark / Rane): reads Engine Library/Database2/m.db, read-only, with sqlite3.

The format follows libdjinterop (github.com/xsco/libdjinterop), which reads and writes these databases: its schema
dumps for Engine DJ 2.0–5.0 and its blob codecs (`engine/v2/quick_cues_blob.cpp`, `track_data_blob.cpp`). The only
real m.db at hand was empty, so reading rows is checked against databases built on those schemas only. Untested on a
library Engine DJ itself filled.
"""

import struct
import zlib
from datetime import UTC, datetime
from pathlib import Path

from .base import (
    OS,
    Cue,
    Kind,
    LibraryMissing,
    LibraryUnreadable,
    Playlist,
    SetupRow,
    Track,
    home_short,
    open_sqlite,
    user_folder,
)

CUE_NAMES = tuple(f"Hot cue {n}" for n in range(1, 9))
# Information.schemaVersionMajor: 2 (Engine DJ 2.0–4.0) keeps a track's blobs on Track, 3 (4.3 and newer) moved them
# into PerformanceData. Anything else is a format this reader doesn't know.
SCHEMAS = (2, 3)


def _uncompress(blob: bytes | None) -> bytes:
    """Engine's blobs are Qt's qCompress: the length unpacked, 4 bytes big-endian, then zlib. Empty means none."""
    if not blob or len(blob) < 4 or struct.unpack(">I", blob[:4])[0] == 0:
        return b""
    return zlib.decompress(blob[4:])


def sample_rate(track_data: bytes | None) -> float:
    """trackData starts with the sample rate (a big-endian double), then the length in samples."""
    data = _uncompress(track_data)
    return struct.unpack(">d", data[:8])[0] if len(data) >= 8 else 0.0


def quick_cues(blob: bytes | None, rate: float) -> list[Cue]:
    """quickCues: a big-endian int64 count, then per hot cue a label (1-byte length + bytes), its position in samples
    (double, negative when the slot is empty) and an ARGB colour (4 bytes). The main cue follows; it isn't read."""
    data = _uncompress(blob)
    if len(data) < 8 or rate <= 0:
        return []
    (count,), at, cues = struct.unpack(">q", data[:8]), 8, []
    for n in range(count):
        label_length = data[at]
        (samples,) = struct.unpack(">d", data[at + 1 + label_length : at + 9 + label_length])
        at += 1 + label_length + 8 + 4
        if samples >= 0 and n < len(CUE_NAMES):
            cues.append(Cue(CUE_NAMES[n], samples / rate))
    return cues


def _utc(value) -> float | None:
    """lastEditTime: libdjinterop writes "2026-09-23 12:22:19" in UTC; accept a Unix time too."""
    if isinstance(value, int | float):
        return float(value)
    try:
        return datetime.fromisoformat(value).replace(tzinfo=UTC).timestamp() if value else None
    except ValueError:
        return None


def linked_order(rows: list, next_key: str) -> list:
    """Engine orders siblings as a linked list: each row names the id of the one after it (0 for the last). Rows the
    chain doesn't reach (a broken or looping list) follow by id, so none are lost."""
    by_id = {r["id"]: r for r in rows}
    pointed_to = {r[next_key] for r in rows}
    ordered, seen = [], set()
    for head in sorted((r for r in rows if r["id"] not in pointed_to), key=lambda r: r["id"]):
        r = head
        while r is not None and r["id"] not in seen:
            seen.add(r["id"])
            ordered.append(r)
            r = by_id.get(r[next_key])
    return ordered + sorted((r for r in rows if r["id"] not in seen), key=lambda r: r["id"])


class EngineReader:
    def __init__(self, path: Path):
        self._db = open_sqlite(path)
        info = self._db.execute("SELECT uuid, schemaVersionMajor FROM Information").fetchone()
        if info is None or info["schemaVersionMajor"] not in SCHEMAS:
            self._db.close()
            raise LibraryUnreadable(f"Engine DJ database schema {info and info['schemaVersionMajor']} isn't supported")
        self._uuid = info["uuid"]
        tables = {r[0] for r in self._db.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        self._blobs = "PerformanceData" if "PerformanceData" in tables else "Track"
        self._blob_id = "trackId" if self._blobs == "PerformanceData" else "id"
        self.software = "Engine DJ"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        self._db.close()

    def _entries(self, list_id: int) -> list:
        """A playlist's entries in order. Only those of this database: an entry from another one (a drive's library
        merged in) names a track id that means a different track here."""
        rows = self._db.execute(
            "SELECT id, trackId, nextEntityId, databaseUuid FROM PlaylistEntity WHERE listId = ?", (list_id,)
        ).fetchall()
        own = [r for r in rows if not r["databaseUuid"] or r["databaseUuid"] == self._uuid]
        return linked_order(own, "nextEntityId")

    def playlists(self) -> list[Playlist]:
        rows = self._db.execute("SELECT id, title, parentListId, nextListId, lastEditTime FROM Playlist").fetchall()
        by_id = {r["id"]: r for r in rows}

        def path(r) -> tuple[str, ...]:
            parts, seen = [r["title"] or ""], {r["id"]}
            while r["parentListId"] in by_id and r["parentListId"] not in seen:
                r = by_id[r["parentListId"]]
                seen.add(r["id"])
                parts.append(r["title"] or "")
            return tuple(reversed(parts))

        # The sidebar order: depth first, each list's children in their linked order. A list can hold tracks and
        # other lists at once, so every list is a playlist, folders included.
        children: dict = {}
        for r in rows:
            children.setdefault(r["parentListId"] if r["parentListId"] in by_id else 0, []).append(r)
        order: dict = {}

        def walk(parent) -> None:
            for r in linked_order(children.get(parent, []), "nextListId"):
                if r["id"] not in order:
                    order[r["id"]] = len(order)
                    walk(r["id"])

        walk(0)
        found = [
            Playlist(
                str(r["id"]),
                path(r),
                len(self._entries(r["id"])),
                order.get(r["id"], len(rows)),
                _utc(r["lastEditTime"]),
            )
            for r in rows
        ]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        ids = [e["trackId"] for e in self._entries(int(playlist_id))]
        marks = ",".join("?" * len(ids))
        tracks = {r["id"]: r for r in self._db.execute(f"SELECT * FROM Track WHERE id IN ({marks})", ids)}
        blobs = {
            r[self._blob_id]: r
            for r in self._db.execute(
                f"SELECT {self._blob_id}, trackData, quickCues FROM {self._blobs} WHERE {self._blob_id} IN ({marks})",
                ids,
            )
        }
        found = []
        for i in ids:
            if i not in tracks:
                continue
            t, b = tracks[i], blobs.get(i)
            try:
                cues = quick_cues(b["quickCues"], sample_rate(b["trackData"])) if b else []
            except (struct.error, zlib.error, IndexError):
                cues = []  # a damaged blob: the track plays as one without cues, with its timing note
            found.append(
                Track(
                    title=t["title"] or t["filename"] or "",
                    artist=t["artist"] or "",
                    length=float(t["length"] or 0),
                    bpm=float(t["bpmAnalyzed"] or t["bpm"] or 0),
                    cues=tuple(sorted(cues, key=lambda c: (c.at, c.name))),
                    id=str(i),
                )
            )
        return found


def default_db() -> Path:
    return user_folder("Music") / "Engine Library" / "Database2" / "m.db"


class EngineKind(Kind):
    id, name, sub = "engine", "Engine DJ", "Reads the Engine library on this computer or a drive"
    ready = True
    file_filter = "Engine DJ library (*.db)"
    cue_names = CUE_NAMES

    def _path(self, path: str | None) -> Path | None:
        # Engine DJ Desktop has no Linux version, but a drive prepared for Engine hardware can still be chosen there.
        return Path(path) if path else None if OS == "linux" else default_db()

    def setup_row(self, path: str | None) -> SetupRow:
        db = self._path(path)
        if db and db.is_file():
            return SetupRow("found", home_short(db), True)
        if OS == "linux":
            return SetupRow("not on Linux", "Choose Engine Library/Database2/m.db on a drive", False)
        return SetupRow("not found", "Engine DJ isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        db = self._path(path)
        return [db, db.with_name(db.name + "-wal")] if db else []

    def open(self, path: str | None) -> EngineReader:
        db = self._path(path)
        if not db:
            raise LibraryMissing
        try:
            reader = EngineReader(db)  # open_sqlite raises LibraryMissing / LibraryUnreadable
            reader.playlists()  # a database that isn't Engine's fails here, not on the first playlist
            return reader
        except (LibraryMissing, LibraryUnreadable):
            raise
        except Exception as e:  # sqlite3.Error, or a blob that doesn't decode
            raise LibraryUnreadable(str(e)) from e

    def source(self, path: str | None) -> str:
        return "m.db"
