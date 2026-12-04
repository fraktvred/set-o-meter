"""rekordbox 6 and 7: reads master.db through pyrekordbox, which finds the library and unlocks it itself."""

import logging
from pathlib import Path

from .base import OS, Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short

# djmdCue.Kind → hot cue letter. Kind 0 is a memory cue (not addressable by name, so not read); 4 never appears.
# Checked against a rekordbox 7 library and its XML export, where POSITION_MARK Num 0–7 are A–H.
KIND_TO_LETTER = {1: "A", 2: "B", 3: "C", 5: "D", 6: "E", 7: "F", 8: "G", 9: "H"}
CUE_NAMES = tuple(f"Hot cue {letter}" for letter in KIND_TO_LETTER.values())
FOLDER, SMART = 1, 4  # djmdPlaylist.Attribute; 0 is a plain playlist


class RekordboxReader:
    def __init__(self, db_path: Path | None = None):
        logging.getLogger("pyrekordbox").setLevel(logging.ERROR)  # "Rekordbox is running!" is expected and harmless
        from pyrekordbox import MasterDatabase  # imported here: it takes 0.2–0.5 s, and only this reader needs it
        from pyrekordbox.masterdb import models

        self._models = models
        self._db = MasterDatabase(path=db_path) if db_path else MasterDatabase()
        self.software = "rekordbox"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        self._db.close()

    def playlists(self) -> list[Playlist]:
        nodes = list(self._db.get_playlist())
        by_id = {p.ID: p for p in nodes}

        def path(p) -> tuple[str, ...]:
            parts = [p.Name]
            while p.ParentID in by_id:
                p = by_id[p.ParentID]
                parts.append(p.Name)
            return tuple(reversed(parts))

        def count(p) -> int:
            return self._db.get_playlist_contents(p).count() if p.Attribute == SMART else len(p.Songs)

        def changed(p) -> float:
            # Adding or reordering tracks stamps the song rows, not always the playlist row: take the newest.
            # shortcut: a removed track leaves no row behind, so a removal alone may not count as a change.
            return max([p.updated_at, *(s.updated_at for s in p.Songs)]).timestamp()

        # The sidebar order: depth first, each folder's children by Seq.
        children: dict = {}
        for p in nodes:
            children.setdefault(p.ParentID if p.ParentID in by_id else None, []).append(p)
        order: dict = {}

        def walk(parent) -> None:
            for p in sorted(children.get(parent, []), key=lambda p: p.Seq or 0):
                order[p.ID] = len(order)
                walk(p.ID)

        walk(None)
        found = [
            Playlist(str(p.ID), path(p), count(p), order[p.ID], changed(p)) for p in nodes if p.Attribute != FOLDER
        ]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        m = self._models
        playlist = self._db.get_playlist(ID=playlist_id)
        if playlist.Attribute == SMART:
            # Untested: no smart playlist was at hand. pyrekordbox evaluates the smart rules; the order is its own.
            contents = list(self._db.get_playlist_contents(playlist))
        else:
            contents = [s.Content for s in sorted(playlist.Songs, key=lambda s: s.TrackNo)]

        cues: dict[str, list[Cue]] = {}
        ids = {c.ID for c in contents}
        rows = self._db.query(m.DjmdCue).filter(
            m.DjmdCue.ContentID.in_(ids),
            m.DjmdCue.rb_local_deleted == 0,
            m.DjmdCue.Kind.in_(KIND_TO_LETTER),
        )
        for r in rows:
            loop = (r.OutMsec or -1) > 0  # OutMsec is -1 on a plain cue
            cues.setdefault(r.ContentID, []).append(Cue(f"Hot cue {KIND_TO_LETTER[r.Kind]}", r.InMsec / 1000, loop))

        return [
            Track(
                title=c.Title or "",
                artist=c.Artist.Name if c.Artist else "",
                length=float(c.Length or 0),
                bpm=(c.BPM or 0) / 100,  # stored as BPM × 100
                cues=tuple(sorted(cues.get(c.ID, ()), key=lambda cue: (cue.at, cue.name))),
                id=str(c.ID),
            )
            for c in contents
        ]


def find_db() -> tuple[Path, str] | None:
    """master.db of the newest rekordbox installed, as pyrekordbox finds it, and that rekordbox's name."""
    if OS == "linux":
        return None
    try:
        from pyrekordbox import config
    except ImportError:
        return None
    for major in ("7", "6"):
        try:
            path = Path(config.get_config(f"rekordbox{major}", "db_path"))
        except Exception:  # pyrekordbox raises plain errors when a version isn't installed
            continue
        if path.is_file():
            return path, f"rekordbox {major}"
    return None


class RekordboxKind(Kind):
    """rekordbox 6 or 7, read from master.db where rekordbox keeps it, or from a master.db the user points to."""

    id, name, sub = "rekordbox", "rekordbox 6 or 7", "Reads the library directly"
    ready = True
    file_filter = "rekordbox database (*.db)"
    cue_names = CUE_NAMES

    def setup_row(self, path: str | None) -> SetupRow:
        if OS == "linux":
            return SetupRow("not on Linux", "Use an XML export from rekordbox 6 or 7", False)
        found = find_db()
        if found:
            return SetupRow("found", home_short(found[0]), True)
        return SetupRow("not found", "rekordbox 6 or 7 isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        db = Path(path) if path else (find_db() or (None,))[0]
        # rekordbox writes to SQLite's write-ahead file first and folds it into master.db later
        return [db, db.with_name(db.name + "-wal")] if db else []

    def open(self, path: str | None) -> RekordboxReader:
        db, software = (Path(path), "rekordbox") if path else find_db() or (None, "")
        if not db or not db.is_file():
            raise LibraryMissing
        try:
            reader = RekordboxReader(db)
            reader.software = software
            reader.playlists()  # decrypting happens lazily: fail here, not on the first playlist
            return reader
        except Exception as e:
            raise LibraryUnreadable(str(e)) from e

    def source(self, path: str | None) -> str:
        return Path(path).name if path else "master.db"
