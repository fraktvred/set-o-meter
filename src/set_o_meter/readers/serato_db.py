"""Serato DJ 4 and 5: the library is master.sqlite (read-only), no longer the _Serato_ folder's files.

Serato 4 moved its library into SQLite: `master.sqlite` in Serato's application data folder is what its sidebar shows,
the crates of connected drives included. It ignores `Subcrates/*.crate`, so a crate made in Serato 4 may never reach
those files; `database V2` is still written on quit. Hot cues stay in the audio files' tags.

Tables read: `container` (crates: `type` 0 a space's root, 1 a crate, 2 a smart crate; `parent_id`, `list_order`),
`space` (only "Serato Library"; "Prepare" is the prepare list), `location_container` and `container_asset` (a crate's
tracks, by `list_order`), `asset` (`name`, `artist`, `bpm`, `length_ms`, `portable_id`, `location_id`), and
`connection` (each drive's database, which places its files). Written from the schema of a real Serato 5.1
master.sqlite (crateCraft's `tests/data/serato510/master.schema.sql`) and how crateCraft and serato-crates-sync read
it. **Untested on a library Serato filled.**
"""

import os
from pathlib import Path, PurePath
from urllib.parse import unquote, urlparse

from .audio_length import audio_length
from .base import OS, Cue, LibraryUnreadable, Playlist, Track, open_sqlite
from .serato_tags import hot_cues

LIBRARY_SPACE = "Serato Library"
ROOT, CRATE = 0, 1  # container.type; smart crates (2) hold rules and aren't listed
TABLES = {"asset", "container", "container_asset", "location_container", "space"}
CUE_NAMES = tuple(f"Hot cue {n}" for n in range(1, 9))


def master_db() -> Path | None:
    if OS == "mac":
        return Path.home() / "Library" / "Application Support" / "Serato" / "Library" / "master.sqlite"
    if OS == "win":
        local = os.environ.get("LOCALAPPDATA")
        return Path(local) / "Serato" / "Library" / "master.sqlite" if local else None
    return None  # Serato has no Linux version


def drive_root(database_uri: str) -> Path | None:
    """A drive's root from its database's location (`connection.database_uri`, a file URI): the folder that holds
    its _Serato_ folder. None when the database isn't in one, as for the computer's own drive."""
    path = unquote(urlparse(database_uri).path) if database_uri.startswith("file:") else database_uri
    if len(path) >= 3 and path[0] == "/" and path[2] == ":":  # "/C:/…" from a Windows file URI
        path = path[1:]
    parts = PurePath(path).parts
    return Path(*parts[: parts.index("_Serato_")]) if "_Serato_" in parts else None


class SeratoDbReader:
    def __init__(self, path: Path):
        self._db = open_sqlite(path)
        tables = {r[0] for r in self._db.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        if not TABLES <= tables:
            self._db.close()
            raise LibraryUnreadable(f"not a Serato library: no {', '.join(sorted(TABLES - tables))}")
        roots = {}
        if "connection" in tables:
            for r in self._db.execute("SELECT location_id, database_uri FROM connection"):
                roots[r["location_id"]] = drive_root(r["database_uri"] or "")
        self._roots = roots
        self.software = "Serato DJ"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        self._db.close()

    def _crates(self) -> list[tuple[int, tuple[str, ...]]]:
        """Every crate as (container id, path), in sidebar order: depth first, each level by list_order. Only top-level
        containers are picked by space: whether a subcrate carries its space_id too isn't known."""
        library = {
            r[0] for r in self._db.execute("SELECT c.id FROM container c JOIN space s ON s.id = c.space_id "
                                           "WHERE s.name = ? AND ifnull(c.parent_id, 0) = 0", (LIBRARY_SPACE,))
        }  # fmt: skip
        children: dict = {}
        for r in self._db.execute("SELECT id, parent_id, name, type, list_order FROM container"):
            parent = r["parent_id"] or None  # a top-level container's parent is NULL, or 0 in some writers' rows
            if parent is not None or r["id"] in library:
                children.setdefault(parent, []).append(r)
        found: list[tuple[int, tuple[str, ...]]] = []

        def walk(parent, path: tuple[str, ...], seen: set) -> None:
            for r in sorted(children.get(parent, []), key=lambda r: (r["list_order"], r["id"])):
                if r["id"] in seen:
                    continue  # a loop in a damaged database
                own = path if r["type"] == ROOT else (*path, r["name"])
                if r["type"] == CRATE:
                    found.append((r["id"], own))
                walk(r["id"], own, seen | {r["id"]})

        walk(None, (), set())
        return found

    def playlists(self) -> list[Playlist]:
        stats = {
            r["container_id"]: (r["n"], r["added"])
            for r in self._db.execute(
                """SELECT lc.container_id, count(*) AS n, max(ca.time_added) AS added FROM container_asset ca
                   JOIN location_container lc ON lc.id = ca.location_container_id GROUP BY lc.container_id"""
            )
        }
        created = {r["id"]: r["time_added"] for r in self._db.execute("SELECT id, time_added FROM container")}
        found = []
        for order, (cid, path) in enumerate(self._crates()):
            n, added = stats.get(cid, (0, None))
            changed = max(filter(None, (added, created.get(cid))), default=None)
            # The id is the path joined as Serato 3's crate files name it, so lines saved there carry over.
            found.append(Playlist("%%".join(path), path, n, order, float(changed) if changed else None))
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        cid = next(cid for cid, path in self._crates() if "%%".join(path) == playlist_id)
        rows = self._db.execute(
            """SELECT a.* FROM container_asset ca
               JOIN location_container lc ON lc.id = ca.location_container_id
               JOIN asset a ON a.id = ca.asset_id
               WHERE lc.container_id = ? ORDER BY ca.list_order, ca.id""",
            (cid,),
        ).fetchall()
        return [self._track(r) for r in rows]

    def _file(self, portable_id: str, location_id) -> Path:
        """Paths are stored without their drive: from the drive's root on a connected drive, from / (or C:\\) on the
        computer's own drive."""
        path = portable_id.replace("\\", "/")
        if path.startswith("/") or path[1:2] == ":":
            return Path(path)
        root = self._roots.get(location_id) or Path(Path.home().anchor)
        return root.joinpath(*PurePath(path).parts)

    def _track(self, r) -> Track:
        file = self._file(r["portable_id"] or "", r["location_id"])
        length = (r["length_ms"] or 0) / 1000 or float(r["length_sec"] or 0) or audio_length(file)
        return Track(
            title=r["name"] or PurePath((r["portable_id"] or "").replace("\\", "/")).stem,
            artist=r["artist"] or "",
            length=length,
            bpm=float(r["bpm"] or 0),
            cues=tuple(sorted((Cue(f"Hot cue {i + 1}", at) for i, at in hot_cues(file) if i < 8), key=lambda c: c.at)),
            id=r["portable_id"] or str(r["id"]),  # the path, as Serato 3's reader names tracks
        )
