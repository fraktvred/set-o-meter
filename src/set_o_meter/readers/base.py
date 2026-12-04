"""What every library reader returns. Readers only read: none of them ever writes to a library."""

from dataclasses import dataclass, field
from typing import Protocol


@dataclass(frozen=True)
class Cue:
    name: str  # the DJ software's own name for the slot, e.g. "Hot cue A", so the Setup mapping speaks its words
    at: float  # seconds from the start of the file
    loop: bool = False


@dataclass(frozen=True)
class Track:
    title: str
    artist: str = ""
    length: float = 0.0  # seconds; 0 when the library doesn't know it (streams, broken files)
    bpm: float = 0.0  # 0 when not analysed
    cues: tuple[Cue, ...] = field(default=())
    id: str = ""  # the library's own id for the track: the saved set-end line follows it, not a position

    def cue(self, name: str) -> Cue | None:
        return next((c for c in self.cues if c.name == name), None)


@dataclass(frozen=True)
class Playlist:
    id: str  # stable within one library: what the per-playlist set-end line is saved under
    path: tuple[str, ...]  # folders, then the playlist's own name
    count: int
    order: int = 0  # position in the DJ software's own sidebar, for the "As in rekordbox" playlist order
    changed: float | None = None  # Unix time its track list last changed; None where the software keeps no date

    @property
    def name(self) -> str:
        return self.path[-1]


class Reader(Protocol):
    software: str  # shown in the status strip, e.g. "rekordbox 7"
    cue_names: tuple[str, ...]  # every cue slot this software has, in its own order; the first four are the default A–D

    def playlists(self) -> list[Playlist]: ...

    def tracks(self, playlist_id: str) -> list[Track]:
        """The playlist's entries in playlist order, `-----` set-end tracks included. Cues sorted by time, so two reads
        of an unchanged playlist compare equal."""
        ...

    def close(self) -> None: ...
