"""rekordbox 6 and 7: reads master.db through pyrekordbox, which finds the library and unlocks it itself."""

import logging
from pathlib import Path

from .base import MEMORY_CUE_NAMES, Cue, Playlist, Track, memory_cues

# djmdCue.Kind → hot cue letter; 0 is a memory cue, 4 never appears.
# Checked against a rekordbox 7 library and its XML export, where POSITION_MARK Num 0–7 are A–H.
KIND_TO_LETTER = {1: "A", 2: "B", 3: "C", 5: "D", 6: "E", 7: "F", 8: "G", 9: "H"}
MEMORY = 0
CUE_NAMES = (*(f"Hot cue {letter}" for letter in KIND_TO_LETTER.values()), *MEMORY_CUE_NAMES)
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

        found = [Playlist(str(p.ID), path(p), count(p)) for p in nodes if p.Attribute != FOLDER]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        m = self._models
        playlist = self._db.get_playlist(ID=playlist_id)
        if playlist.Attribute == SMART:
            # Untested: no smart playlist was at hand. pyrekordbox evaluates the smart rules; the order is its own.
            contents = list(self._db.get_playlist_contents(playlist))
        else:
            contents = [s.Content for s in sorted(playlist.Songs, key=lambda s: s.TrackNo)]

        hot: dict[str, list[Cue]] = {}
        memory: dict[str, list[Cue]] = {}
        ids = {c.ID for c in contents}
        rows = self._db.query(m.DjmdCue).filter(
            m.DjmdCue.ContentID.in_(ids),
            m.DjmdCue.rb_local_deleted == 0,
            m.DjmdCue.Kind.in_([*KIND_TO_LETTER, MEMORY]),
        )
        for r in rows:
            loop = (r.OutMsec or -1) > 0  # OutMsec is -1 on a plain cue
            if r.Kind == MEMORY:
                memory.setdefault(r.ContentID, []).append(Cue("", r.InMsec / 1000, loop))
            else:
                hot.setdefault(r.ContentID, []).append(Cue(f"Hot cue {KIND_TO_LETTER[r.Kind]}", r.InMsec / 1000, loop))

        return [
            Track(
                title=c.Title or "",
                artist=c.Artist.Name if c.Artist else "",
                length=float(c.Length or 0),
                bpm=(c.BPM or 0) / 100,  # stored as BPM × 100
                cues=(*hot.get(c.ID, ()), *memory_cues(memory.get(c.ID, []))),
            )
            for c in contents
        ]
