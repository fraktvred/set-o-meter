"""What every library reader returns. Readers only read: none of them ever writes to a library."""

from dataclasses import dataclass, field
from typing import Protocol


@dataclass(frozen=True)
class Cue:
    name: str  # the DJ software's own name for the slot, e.g. "Hot cue A", so the Setup mapping speaks its words
    at: float  # seconds from the start of the file
    loop: bool = False


MEMORY_SLOTS = 8
LAST_MEMORY = "Last memory cue"
MEMORY_CUE_NAMES = (*(f"Memory cue {i}" for i in range(1, MEMORY_SLOTS + 1)), LAST_MEMORY)


def memory_cues(cues: list[Cue]) -> list[Cue]:
    """Memory cues have no slot of their own, so they are named by position in the track: "Memory cue 1" is the
    earliest. The latest is also "Last memory cue", which suits a track-end mapping whatever the count."""
    ordered = sorted(cues, key=lambda c: c.at)
    named = [Cue(f"Memory cue {i}", c.at, c.loop) for i, c in enumerate(ordered[:MEMORY_SLOTS], 1)]
    return [*named, Cue(LAST_MEMORY, ordered[-1].at, ordered[-1].loop)] if ordered else []


@dataclass(frozen=True)
class Track:
    title: str
    artist: str = ""
    length: float = 0.0  # seconds; 0 when the library doesn't know it (streams, broken files)
    bpm: float = 0.0  # 0 when not analysed
    cues: tuple[Cue, ...] = field(default=())

    def cue(self, name: str) -> Cue | None:
        return next((c for c in self.cues if c.name == name), None)


@dataclass(frozen=True)
class Playlist:
    id: str  # stable within one library: what the per-playlist set-end line is saved under
    path: tuple[str, ...]  # folders, then the playlist's own name
    count: int

    @property
    def name(self) -> str:
        return self.path[-1]


class Reader(Protocol):
    software: str  # shown in the status strip, e.g. "rekordbox 7"
    cue_names: tuple[str, ...]  # every cue slot this software has, in its own order; the first four are the default A–D

    def playlists(self) -> list[Playlist]: ...

    def tracks(self, playlist_id: str) -> list[Track]:
        """The playlist's entries in playlist order, `-----` set-end tracks included."""
        ...
